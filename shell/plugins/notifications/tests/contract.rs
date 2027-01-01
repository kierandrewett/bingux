//! Contract tests of the notifications plugin's hub: toasts and the history centre as nodes on Gnoblin's test compositor, with a
//! backend that records what the hub tells the rest of the shell.
//!
//! They assert what pixels cannot show: that a toast is a node with no click catcher under it, where it goes and how it moves,
//! when it leaves, that the history is a popup over a catcher, and what the hub emits.
#![allow(clippy::type_complexity)]
#[path = "../../../host/tests/support/mod.rs"]
mod support;

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use bingux_shell_host::dock_edge::Edge;
use bingux_shell_host::{Caps, Rect, Stage};
use bingux_shell_notifications::hub::{Backend, Hold, Hub, Out};
use bingux_shell_notifications::model::{Action, Entry, Incoming};
use bingux_shell_notifications::view::Cmd;
use bingux_ui::embed::Appearance;
use gnoblin_tree_client::tree_mirror::MirrorValue;
use support::Rig;

#[derive(Default)]
struct Fake {
    outs: RefCell<Vec<Out>>,
    invoked: RefCell<Vec<(u32, String)>>,
    dismissed: RefCell<Vec<u32>>,
    wake: RefCell<Option<Instant>>,
    /// The applications that have a window open, and the ones a click can start.
    windows: RefCell<Vec<String>>,
    startable: RefCell<Vec<String>>,
    raised: RefCell<Vec<String>>,
    launched: RefCell<Vec<String>>,
    /// There is no output yet: the session is still starting.
    no_output: std::cell::Cell<bool>,
}

impl Backend for Fake {
    fn invoke(&self, id: u32, action: &str) {
        self.invoked.borrow_mut().push((id, action.to_owned()));
    }

    fn dismiss(&self, id: u32) {
        self.dismissed.borrow_mut().push(id);
    }

    fn persist(&self, _text: String) {}

    fn out(&self, out: Out) {
        self.outs.borrow_mut().push(out);
    }

    fn output(&self) -> Option<Rect> {
        (!self.no_output.get()).then(|| Rect::new(0.0, 0.0, 1920.0, 1080.0))
    }

    fn wake_at(&self, at: Option<Instant>) {
        *self.wake.borrow_mut() = at;
    }

    fn can_activate(&self, entry: &Entry) -> bool {
        self.windows.borrow().contains(&entry.app_name)
            || self.startable.borrow().contains(&entry.app_name)
    }

    fn raise(&self, entry: &Entry) -> bool {
        let has = self.windows.borrow().contains(&entry.app_name);
        if has {
            self.raised.borrow_mut().push(entry.app_name.clone());
        }
        has
    }

    fn launch(&self, entry: &Entry) -> bool {
        let has = self.startable.borrow().contains(&entry.app_name);
        if has {
            self.launched.borrow_mut().push(entry.app_name.clone());
        }
        has
    }
}

struct Setup {
    rig: Rig,
    hub: Rc<Hub>,
    backend: Rc<Fake>,
}

fn setup() -> Setup {
    let mut rig = Rig::new(&[(10, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0)]);
    let backend = Rc::new(Fake::default());
    let appearance = Appearance {
        reduced_motion: false,
        ..Appearance::default()
    };
    let hub = Hub::new("test", backend.clone(), appearance);
    rig.start();
    let caps: Caps = rig.shell.caps();
    hub.install(rig.shell.handle(), rig.shell.waker(), &caps);
    Setup { rig, hub, backend }
}

fn message(id: u32, summary: &str) -> Incoming {
    Incoming {
        id,
        app_name: "Files".to_owned(),
        summary: summary.to_owned(),
        expire_ms: -1,
        ..Incoming::default()
    }
}

#[test]
fn a_toast_is_a_card_with_no_click_catcher_at_the_top_right() {
    let mut s = setup();
    s.hub.received(message(1, "Hello"), 0, s.rig.now);
    s.rig.advance(Duration::from_millis(10));
    let popups = s.rig.shell.open_popups();
    assert_eq!(popups.len(), 1, "one toast is one node");
    let rect = s
        .rig
        .shell
        .popup_rect(popups[0])
        .expect("the toast has a rectangle");
    assert_eq!((rect.x, rect.y, rect.width), (1524.0, 40.0, 384.0));
    assert!(
        s.rig.comp.named("bingux-popups-catcher DP-1").is_none(),
        "nothing catches the clicks beside a toast"
    );
    assert!(s.rig.comp.named("bingux-cards DP-1").is_some());
    assert!(s.rig.warnings().is_empty(), "{:?}", s.rig.warnings());
}

#[test]
fn a_second_toast_goes_above_the_first_and_the_first_moves_down() {
    let mut s = setup();
    s.hub.received(message(1, "First"), 0, s.rig.now);
    s.rig.advance(Duration::from_millis(10));
    s.hub.received(message(2, "Second"), 1, s.rig.now);
    s.rig.advance(Duration::from_millis(10));
    wait_drawn(&mut s, 2);
    assert_eq!(s.hub.toast_keys(), ["test:2", "test:1"]);
    let tops: Vec<f64> = s
        .rig
        .shell
        .open_popups()
        .iter()
        .map(|p| s.rig.shell.popup_rect(*p).expect("rect").y)
        .collect();
    assert_eq!(tops.len(), 2);
    assert!(tops.contains(&40.0), "the newest is at 40: {tops:?}");
    assert!(
        tops.iter().any(|y| *y > 40.0),
        "the older one made room: {tops:?}"
    );
}

#[test]
fn a_toast_that_expires_slides_out_and_stays_in_the_history() {
    let mut s = setup();
    s.hub.received(message(1, "Hello"), 0, s.rig.now);
    s.rig.advance(Duration::from_millis(10));
    let at = s.rig.now + Duration::from_millis(4100);
    s.rig.now = at;
    s.hub.advance(at);
    assert!(s.hub.toast_keys().is_empty(), "the toast is archived");
    assert_eq!(s.hub.count(), 1, "its card is kept");
    assert!(s.backend.outs.borrow().contains(&Out::Archived));
    s.rig.advance(Duration::from_millis(500));
    s.hub.advance(s.rig.now);
    s.rig.advance(Duration::from_millis(50));
    assert!(
        s.rig.shell.open_popups().is_empty(),
        "the node is gone after its slide"
    );
}

fn shown(s: &Setup, popup: bingux_shell_host::PopupId) -> bool {
    let node = s.rig.node(&format!("bingux-toast#{}", popup.0));
    !matches!(
        s.rig.comp.value(node.0, "visible"),
        Some(MirrorValue::Bool(false))
    )
}

#[test]
fn while_the_capture_selector_is_open_the_toasts_are_hidden_and_come_back_as_they_were() {
    // `NotificationSurface.qml:54-63`: `visible: !inputSuspended`, `contentItem.enabled: !inputSuspended`.
    let mut s = setup();
    s.hub.received(message(1, "Before"), 0, s.rig.now);
    s.rig.advance(Duration::from_millis(10));
    let before = s.rig.shell.open_popups()[0];
    assert!(shown(&s, before));

    s.hub.set_suspended(Hold::Capture, true);
    s.rig.advance(Duration::from_millis(10));
    assert!(s.hub.suspended());
    assert!(!shown(&s, before), "the card is neither drawn nor hit");

    s.hub.received(message(2, "During"), 1, s.rig.now);
    s.rig.advance(Duration::from_millis(10));
    let popups = s.rig.shell.open_popups();
    assert_eq!(popups.len(), 2, "a toast that arrives is kept");
    assert!(
        popups.iter().all(|popup| !shown(&s, *popup)),
        "and it is hidden as well"
    );

    s.hub.set_suspended(Hold::Capture, false);
    s.rig.advance(Duration::from_millis(10));
    assert!(popups.iter().all(|popup| shown(&s, *popup)));
    assert!(s.rig.warnings().is_empty(), "{:?}", s.rig.warnings());
}

#[test]
fn a_toast_stays_hidden_until_the_capture_selector_and_the_lock_have_both_let_go() {
    let mut s = setup();
    s.hub.received(message(1, "Before"), 0, s.rig.now);
    s.rig.advance(Duration::from_millis(10));
    let card = s.rig.shell.open_popups()[0];

    s.hub.set_suspended(Hold::Lock, true);
    s.hub.set_suspended(Hold::Capture, true);
    s.rig.advance(Duration::from_millis(10));
    assert!(!shown(&s, card));
    s.hub.set_suspended(Hold::Capture, false);
    s.rig.advance(Duration::from_millis(10));
    assert!(s.hub.suspended());
    assert!(!shown(&s, card), "the lock still holds it");
    s.hub.set_suspended(Hold::Lock, false);
    s.rig.advance(Duration::from_millis(10));
    assert!(!s.hub.suspended());
    assert!(shown(&s, card));
    assert!(s.rig.warnings().is_empty(), "{:?}", s.rig.warnings());
}

#[test]
fn do_not_disturb_sends_a_new_notification_straight_to_the_history() {
    let mut s = setup();
    s.hub.set_do_not_disturb(true, s.rig.now);
    s.hub.received(message(1, "Quiet"), 0, s.rig.now);
    s.rig.advance(Duration::from_millis(10));
    assert!(s.rig.shell.open_popups().is_empty());
    assert_eq!(s.hub.count(), 1);
}

#[test]
fn the_history_is_a_popup_over_a_catcher_and_leaving_it_archives_the_toasts() {
    let mut s = setup();
    s.hub.received(message(1, "Hello"), 0, s.rig.now);
    s.rig.advance(Duration::from_millis(10));
    s.hub.open_history(s.rig.now);
    s.rig.advance(Duration::from_millis(10));
    assert!(s.hub.history_open());
    assert!(
        s.rig.comp.named("bingux-popups-catcher DP-1").is_some(),
        "an outside click closes it"
    );
    assert!(
        s.hub.toast_keys().is_empty(),
        "opening the history hides the toasts"
    );
    assert!(s.backend.outs.borrow().contains(&Out::History(true)));
    s.hub.close_history(s.rig.now);
    assert!(!s.hub.history_open());
    assert!(s.backend.outs.borrow().contains(&Out::History(false)));
}

/// The node of the history's popup, by the name the host gives it.
fn history_node(s: &Setup) -> bingux_shell_host::Nid {
    let popups = s.rig.shell.open_popups();
    assert_eq!(popups.len(), 1, "the history is the one popup");
    s.rig
        .node(&format!("bingux-notifications-history#{}", popups[0].0))
}

#[test]
fn the_history_is_open_only_once_its_popup_has_the_keyboard_so_escape_pressed_then_closes_it() {
    let mut s = setup();
    s.hub.open_history(s.rig.now);
    // The host makes the popup in its next turn, and a key pressed before then goes to whatever else has the keyboard: until
    // it is made the history is not open, whatever has been asked.
    assert!(
        !s.hub.history_open(),
        "the popup is asked for, not made: an Escape now would be lost"
    );
    s.rig.advance(Duration::from_millis(10));
    assert!(s.hub.history_open(), "the popup is made");
    let node = history_node(&s);
    assert_eq!(
        s.rig.stage().focus(),
        Some(node),
        "the moment the history is open, its popup has the keyboard"
    );
    // Escape the instant the history reports open: no turn of the clock in between.
    s.rig.comp.key(node.0, "Escape", "", true);
    s.rig.comp.key(node.0, "Escape", "", false);
    s.rig.turn();
    assert!(!s.hub.history_open(), "Escape closed it");
    assert!(s.backend.outs.borrow().contains(&Out::History(false)));
    assert!(s.rig.warnings().is_empty(), "{:?}", s.rig.warnings());
}

#[test]
fn the_history_is_not_open_until_the_compositor_has_given_its_popup_the_keyboard() {
    let mut s = setup();
    // The compositor answers nothing until the test says: taking the keyboard is a write that waits behind the transaction in
    // flight, so a key sent while it is unanswered is heard by whatever had the keyboard before, and is lost.
    s.rig.comp.hold();
    s.hub.open_history(s.rig.now);
    s.rig.advance(Duration::from_millis(10));
    assert_eq!(s.rig.shell.open_popups().len(), 1, "the popup is made");
    assert!(
        !s.hub.history_open(),
        "the write that gives it the keyboard is not answered: an Escape now would be lost"
    );
    for _ in 0..4 {
        s.rig.comp.release();
        s.rig.turn();
    }
    assert!(s.hub.history_open(), "answered: the popup has the keyboard");
    let node = history_node(&s);
    assert_eq!(s.rig.stage().focus(), Some(node));
    s.rig.comp.key(node.0, "Escape", "", true);
    s.rig.comp.key(node.0, "Escape", "", false);
    s.rig.turn();
    assert!(!s.hub.history_open(), "Escape closed it");
    assert!(s.rig.warnings().is_empty(), "{:?}", s.rig.warnings());
}

#[test]
fn a_second_request_before_the_popup_is_made_adds_none_and_a_toggle_then_closes_it() {
    let mut s = setup();
    s.hub.open_history(s.rig.now);
    s.hub.open_history(s.rig.now);
    s.rig.advance(Duration::from_millis(10));
    assert_eq!(
        s.rig.shell.open_popups().len(),
        1,
        "two requests, one popup"
    );
    assert!(s.hub.history_open());

    let mut s = setup();
    s.hub.open_history(s.rig.now);
    s.hub.toggle_history(s.rig.now);
    s.rig.advance(Duration::from_millis(10));
    assert!(
        !s.hub.history_open(),
        "a toggle before the popup is made closes what was asked for"
    );
    let at = s.rig.now + Duration::from_millis(400);
    s.rig.now = at;
    s.hub.advance(at);
    s.rig.advance(Duration::from_millis(50));
    assert!(
        s.rig.shell.open_popups().is_empty(),
        "the popup is gone after its slide"
    );
    assert!(s.rig.warnings().is_empty(), "{:?}", s.rig.warnings());
}

#[test]
fn clear_all_removes_the_cards_and_tells_the_senders() {
    let s = setup();
    s.hub.received(message(1, "One"), 0, s.rig.now);
    s.hub.received(message(2, "Two"), 1, s.rig.now);
    s.hub.dismiss_all(s.rig.now);
    assert_eq!(s.hub.count(), 0);
    let mut told = s.backend.dismissed.borrow().clone();
    told.sort_unstable();
    assert_eq!(told, [1, 2]);
}

fn from(app: &str, entry: &str, id: u32, summary: &str) -> Incoming {
    Incoming {
        app_name: app.to_owned(),
        desktop_entry: entry.to_owned(),
        ..message(id, summary)
    }
}

fn senders_changed(s: &Setup) -> usize {
    s.backend
        .outs
        .borrow()
        .iter()
        .filter(|out| **out == Out::SendersChanged)
        .count()
}

fn senders(s: &Setup) -> serde_json::Value {
    serde_json::from_str(&s.hub.senders()).expect("the senders are JSON")
}

#[test]
fn the_per_app_export_follows_the_history_and_is_announced_exactly_when_it_changes() {
    let mut s = setup();
    assert_eq!(s.hub.senders(), r#"{"version":1,"groups":[]}"#);
    assert_eq!(senders_changed(&s), 0, "nothing has changed yet");

    s.hub
        .received(from("Mail", "org.example.Mail", 1, "Lunch"), 100, s.rig.now);
    assert_eq!(senders_changed(&s), 1);
    s.hub.received(from("Chat", "", 2, "Hi"), 200, s.rig.now);
    s.hub.received(
        from("Mail", "org.example.Mail", 3, "Re: lunch"),
        300,
        s.rig.now,
    );
    assert_eq!(senders_changed(&s), 3);
    let groups = senders(&s)["groups"].clone();
    assert_eq!(groups.as_array().map(Vec::len), Some(2));
    assert_eq!(groups[0]["desktop_entry"], "org.example.Mail");
    assert_eq!(groups[0]["app_name"], "Mail");
    assert_eq!(groups[0]["unread"], 2);
    assert_eq!(groups[0]["latest"][0]["id"], 3, "the newest first");
    assert_eq!(groups[0]["latest"][0]["summary"], "Re: lunch");
    assert_eq!(groups[0]["latest"][0]["time_ms"], 300);
    assert_eq!(groups[0]["latest"][1]["id"], 1);
    assert_eq!(groups[1]["desktop_entry"], "");
    assert_eq!(groups[1]["app_name"], "Chat");
    assert_eq!(groups[1]["unread"], 1);

    // Opening the history takes the toasts off the screen and changes nothing the answer holds, and neither does an expiry.
    s.hub.open_history(s.rig.now);
    s.rig.advance(Duration::from_millis(10));
    s.hub.closed(2, true, s.rig.now);
    assert_eq!(
        senders_changed(&s),
        3,
        "the same answer is not announced again"
    );

    // A sender that replaces its notification changes what the answer says.
    s.hub
        .received(from("Chat", "", 2, "Hi again"), 400, s.rig.now);
    assert_eq!(senders_changed(&s), 4);
    assert_eq!(senders(&s)["groups"][1]["latest"][0]["summary"], "Hi again");

    // One that is closed goes from the answer.
    s.hub.closed(1, false, s.rig.now);
    assert_eq!(senders_changed(&s), 5);
    assert_eq!(senders(&s)["groups"][0]["unread"], 1);

    s.hub.dismiss_all(s.rig.now);
    assert_eq!(senders_changed(&s), 6);
    assert_eq!(s.hub.senders(), r#"{"version":1,"groups":[]}"#);
}

#[test]
fn a_history_restored_from_the_disk_is_in_the_per_app_export() {
    let s = setup();
    let saved = r#"{"version":1,"entries":[
        {"key":"old:4","session":"old","sourceId":4,"receivedAt":50,"appName":"Mail","desktopEntry":"org.example.Mail",
         "appIcon":"mail-unread","summary":"Kept","body":"from before","image":null}]}"#;
    s.hub.restore(saved);
    assert_eq!(senders_changed(&s), 1);
    let groups = senders(&s)["groups"].clone();
    assert_eq!(groups[0]["unread"], 1);
    assert_eq!(groups[0]["latest"][0]["summary"], "Kept");
    assert_eq!(groups[0]["latest"][0]["icon"], "mail-unread");
    let id = groups[0]["latest"][0]["id"]
        .as_i64()
        .expect("an integer id");
    assert!(id >= 1 << 32, "a restored card has no service id: {id}");
}

/// The id of the newest card of the first sender in the per-app export.
fn newest_card(s: &Setup) -> i64 {
    senders(s)["groups"][0]["latest"][0]["id"]
        .as_i64()
        .expect("an integer id")
}

#[test]
fn a_card_of_the_per_app_export_is_dismissed_by_its_id_as_its_close_button_does() {
    let mut s = setup();
    s.hub
        .received(from("Mail", "org.example.Mail", 1, "Lunch"), 100, s.rig.now);
    s.hub.received(
        from("Mail", "org.example.Mail", 2, "Re: lunch"),
        200,
        s.rig.now,
    );
    s.rig.advance(Duration::from_millis(10));
    let before = senders_changed(&s);
    let id = newest_card(&s);
    assert_eq!(id, 2);
    assert!(s.hub.dismiss_card(id, s.rig.now));
    assert_eq!(*s.backend.dismissed.borrow(), [2], "the sender is told");
    assert_eq!(senders(&s)["groups"][0]["unread"], 1);
    assert_eq!(newest_card(&s), 1);
    assert_eq!(senders_changed(&s), before + 1, "and the dock hears of it");
    assert!(
        !s.hub.dismiss_card(id, s.rig.now),
        "a card that has gone cannot be dismissed again"
    );
    assert!(!s.hub.dismiss_card(77, s.rig.now), "nor one never held");
    assert_eq!(*s.backend.dismissed.borrow(), [2]);
}

#[test]
fn a_button_or_the_click_of_a_card_is_invoked_by_the_cards_id() {
    let mut s = setup();
    s.backend.windows.borrow_mut().push("Mail".to_owned());
    let mut mail = from("Mail", "org.example.Mail", 5, "Lunch");
    mail.actions = vec![
        Action {
            key: "default".to_owned(),
            label: "Open".to_owned(),
        },
        Action {
            key: "reply".to_owned(),
            label: "Reply".to_owned(),
        },
    ];
    s.hub.received(mail, 100, s.rig.now);
    s.rig.advance(Duration::from_millis(10));
    let card = senders(&s)["groups"][0]["latest"][0].clone();
    let id = card["id"].as_i64().expect("an id");
    let keys: Vec<&str> = card["actions"]
        .as_array()
        .expect("actions")
        .iter()
        .filter_map(|action| action["key"].as_str())
        .collect();
    assert_eq!(keys, ["reply"], "the default action is not a button");
    assert_eq!(card["actions"][0]["label"], "Reply");
    assert_eq!(card["clickable"], true, "a window of the sender is open");
    assert_eq!(card["app_name"], "Mail");

    assert!(s.hub.invoke_card(id, "reply", s.rig.now));
    assert_eq!(*s.backend.invoked.borrow(), [(5, "reply".to_owned())]);

    assert!(s.hub.invoke_card(id, "default", s.rig.now));
    assert_eq!(*s.backend.raised.borrow(), ["Mail"]);
    assert_eq!(
        s.backend.invoked.borrow().last(),
        Some(&(5, "default".to_owned())),
        "the click raises the window and tells the sender"
    );

    assert!(!s.hub.invoke_card(99, "reply", s.rig.now), "no such card");
}

#[test]
fn a_button_of_a_card_the_sender_no_longer_holds_does_nothing() {
    let s = setup();
    let saved = r#"{"version":1,"entries":[
        {"key":"old:4","session":"old","sourceId":4,"receivedAt":50,"appName":"Mail","desktopEntry":"org.example.Mail",
         "appIcon":"mail-unread","summary":"Kept","body":"from before","image":null}]}"#;
    s.hub.restore(saved);
    let id = newest_card(&s);
    assert!(!s.hub.invoke_card(id, "reply", s.rig.now));
    assert!(s.backend.invoked.borrow().is_empty());
    assert!(
        s.hub.dismiss_card(id, s.rig.now),
        "a restored card can still be dismissed"
    );
    assert_eq!(s.hub.senders(), r#"{"version":1,"groups":[]}"#);
}

/// The rectangle of each toast, newest first.
fn toast_rects(s: &Setup) -> Vec<Rect> {
    s.hub
        .toast_popups()
        .iter()
        .map(|p| s.rig.shell.popup_rect(*p).expect("a toast has a rectangle"))
        .collect()
}

#[test]
fn a_column_taller_than_the_output_scrolls_a_notch_at_a_time_and_stops_at_its_ends() {
    let mut s = setup();
    for id in 1..=14 {
        s.hub
            .received(message(id, &format!("Message {id}")), 0, s.rig.now);
        s.rig.advance(Duration::from_millis(10));
    }
    wait_drawn(&mut s, 14);
    let before = toast_rects(&s);
    assert_eq!(before.len(), 14);
    assert_eq!(before[0].y, 40.0, "the newest is at the top");
    // One notch of the wheel is the axis value 15; the column moves 160 px.
    s.hub.wheel(15.0);
    s.rig.advance(Duration::from_millis(10));
    assert_eq!(toast_rects(&s)[0].y, 40.0 - 160.0);
    s.hub.wheel(-150.0);
    s.rig.advance(Duration::from_millis(10));
    assert_eq!(
        toast_rects(&s)[0].y,
        40.0,
        "it never scrolls above its start"
    );
    s.hub.wheel(15.0 * 500.0);
    s.rig.advance(Duration::from_millis(10));
    let last = *toast_rects(&s).last().expect("toasts");
    assert_eq!(
        last.y + last.height,
        1080.0 - 12.0 - 16.0,
        "the last toast ends 16 px above the viewport's bottom"
    );
    assert!(s.rig.warnings().is_empty(), "{:?}", s.rig.warnings());
}

#[test]
fn the_toasts_that_end_in_the_columns_last_64_px_take_their_share_of_its_fade_and_lose_it_at_the_end()
 {
    // `NotificationStack.qml:346-377`: one mask over the viewport, 64 px long, while the column goes on below it.
    let mut s = setup();
    for id in 1..=14 {
        s.hub
            .received(message(id, &format!("Message {id}")), 0, s.rig.now);
        s.rig.advance(Duration::from_millis(10));
    }
    s.rig.advance(Duration::from_millis(600));
    let fades = s.hub.toast_fades();
    assert_eq!(fades.len(), 14);
    assert!(fades[0].is_none(), "the top of the column is whole");
    let (shift, strength) = fades
        .iter()
        .flatten()
        .next_back()
        .copied()
        .expect("the toast cut by the viewport has a share");
    assert_eq!(strength, 1.0, "the column goes on below: all of it");
    assert!(
        shift > 0.0,
        "the last one is cut by the viewport's edge: {shift}"
    );
    assert!(
        fades.iter().flatten().count() >= 1,
        "at least the toast at the edge fades"
    );
    // The wheel to the end: nothing is below, so nothing fades.
    s.hub.wheel(15.0 * 500.0);
    s.rig.advance(Duration::from_millis(600));
    assert!(
        s.hub.toast_fades().iter().all(Option::is_none),
        "{:?}",
        s.hub.toast_fades()
    );
    // Back at the top the column goes on below the viewport again: the cards in the ramp fade once more.
    s.hub.wheel(-15.0 * 500.0);
    s.rig.advance(Duration::from_millis(600));
    assert!(s.hub.toast_fades().iter().flatten().count() >= 1);
    assert!(s.rig.warnings().is_empty(), "{:?}", s.rig.warnings());
}

#[test]
fn a_column_that_fits_does_not_scroll() {
    let mut s = setup();
    s.hub.received(message(1, "Only"), 0, s.rig.now);
    s.rig.advance(Duration::from_millis(10));
    s.hub.wheel(15.0 * 3.0);
    s.rig.advance(Duration::from_millis(10));
    assert_eq!(toast_rects(&s)[0].y, 40.0);
}

#[test]
fn every_toast_is_cut_to_the_columns_viewport_at_the_outputs_right_edge() {
    let mut s = setup();
    s.hub.received(message(1, "Hello"), 0, s.rig.now);
    s.rig.advance(Duration::from_millis(50));
    let popup = s.hub.toast_popups()[0];
    let group = s
        .rig
        .comp
        .named(&format!("bingux-toast#{} clip", popup.0))
        .expect("the toast sits in a clipping group");
    let card = toast_rects(&s)[0];
    let (x, y, w, h) = (
        s.rig.comp.number(group, "x"),
        s.rig.comp.number(group, "y"),
        s.rig.comp.number(group, "width"),
        s.rig.comp.number(group, "height"),
    );
    assert_eq!((x, y, w), (1920.0 - 396.0, 40.0, 396.0));
    assert_eq!(h, card.height + 16.0, "as tall as the column and its room");
}

#[test]
fn a_click_on_a_card_with_no_default_action_raises_the_window_or_starts_the_application() {
    let mut s = setup();
    s.backend.windows.borrow_mut().push("Files".to_owned());
    s.hub.received(message(1, "Done"), 0, s.rig.now);
    s.rig.advance(Duration::from_millis(10));
    s.hub
        .command(Cmd::Activate("test:1".to_owned()), true, s.rig.now);
    assert_eq!(*s.backend.raised.borrow(), ["Files"]);
    assert!(s.backend.launched.borrow().is_empty());
    assert!(
        s.hub.toast_keys().is_empty(),
        "the toast goes to the history"
    );
    assert_eq!(s.hub.count(), 1);
    assert!(
        s.backend.invoked.borrow().is_empty(),
        "no sender action to call"
    );

    s.backend.windows.borrow_mut().clear();
    s.backend.startable.borrow_mut().push("Mail".to_owned());
    let mut mail = message(2, "New mail");
    mail.app_name = "Mail".to_owned();
    s.hub.received(mail, 1, s.rig.now);
    s.hub
        .command(Cmd::Activate("test:2".to_owned()), true, s.rig.now);
    assert_eq!(*s.backend.launched.borrow(), ["Mail"]);

    let mut nobody = message(3, "Nobody");
    nobody.app_name = "Nobody".to_owned();
    s.hub.received(nobody, 2, s.rig.now);
    s.hub
        .command(Cmd::Activate("test:3".to_owned()), true, s.rig.now);
    assert_eq!(
        s.hub.toast_keys(),
        ["test:3"],
        "nothing to do: the toast stays"
    );
}

#[test]
fn a_click_on_a_card_with_a_default_action_raises_the_window_and_tells_the_sender() {
    let s = setup();
    s.backend.windows.borrow_mut().push("Files".to_owned());
    let mut with_default = message(1, "Done");
    with_default.actions = vec![Action {
        key: "default".to_owned(),
        label: "Open".to_owned(),
    }];
    s.hub.received(with_default, 0, s.rig.now);
    s.hub
        .command(Cmd::Activate("test:1".to_owned()), true, s.rig.now);
    assert_eq!(*s.backend.raised.borrow(), ["Files"]);
    assert_eq!(*s.backend.invoked.borrow(), [(1, "default".to_owned())]);
}

#[test]
fn what_arrives_while_the_user_is_away_stays_until_it_is_dismissed() {
    let mut s = setup();
    s.hub.received(message(1, "Before"), 0, s.rig.now);
    s.hub.set_away(true);
    s.hub.received(message(2, "While away"), 1, s.rig.now);
    let later = s.rig.now + Duration::from_secs(60);
    s.rig.now = later;
    s.hub.advance(later);
    assert_eq!(
        s.hub.toast_keys(),
        ["test:2"],
        "the first expired, the second stays"
    );
    // The same notification sent again keeps staying, even after the user is back.
    s.hub.set_away(false);
    s.hub.received(message(2, "While away, again"), 1, later);
    let much_later = later + Duration::from_secs(60);
    s.hub.advance(much_later);
    assert_eq!(s.hub.toast_keys(), ["test:2"]);
}

#[test]
fn clear_all_slides_the_cards_out_before_it_removes_them() {
    let mut s = setup();
    s.hub.received(message(1, "One"), 0, s.rig.now);
    s.hub.received(message(2, "Two"), 1, s.rig.now);
    s.hub.open_history(s.rig.now);
    s.rig.advance(Duration::from_millis(10));
    s.hub.command(Cmd::Clear, false, s.rig.now);
    assert_eq!(s.hub.count(), 2, "the cards are sliding out");
    assert!(s.backend.dismissed.borrow().is_empty());
    let due = s.rig.now + Duration::from_millis(430);
    s.rig.now = due;
    s.hub.advance(due);
    assert_eq!(s.hub.count(), 0);
    assert_eq!(s.backend.dismissed.borrow().len(), 2);
}

fn dock_at(top: f64, visible: bool) -> Edge {
    Edge {
        output: "DP-1".to_owned(),
        top,
        visible,
    }
}

#[test]
fn the_history_list_keeps_clear_of_the_dock_the_dock_reports() {
    let s = setup();
    // No dock reports, as in the QML with `desktop.dock` off (`max(104, 96)`): 80 % of the output less 40 is under what is left
    // (1080 - 104 - 8 - 40 - 40 = 888).
    assert_eq!(s.hub.history_limit(), 824.0);
    // An icon of 80: the dock's edge is at 120, which is over the 104 the default dock keeps; the list still has its 80 %.
    s.hub.follow_dock(&dock_at(120.0, true));
    assert_eq!(s.hub.history_limit(), 824.0);
    // A dock whose edge is 400 up leaves 1080 - 400 - 8 - 40 - 40 = 592.
    s.hub.follow_dock(&dock_at(400.0, true));
    assert_eq!(s.hub.history_limit(), 592.0);
    // A hidden dock still keeps the room its surface had (`max(Theme.dockExclusiveHeight, dockTopFromBottom)`): only search is freed.
    s.hub.follow_dock(&dock_at(96.0, false));
    assert_eq!(s.hub.history_limit(), 824.0);
    s.hub.follow_dock(&Edge::absent());
    assert_eq!(s.hub.history_limit(), 824.0);
}

// ---- toast motion -------------------------------------------------------------------------------------------------------

use bingux_shell_host::Nid;
use bingux_ui::desktop::Swipe;
use gnoblin_tree_client::tree_mirror::TxOp;

/// The node of the `index`th toast, newest first.
fn toast_node(s: &Setup, index: usize) -> Nid {
    let popup = s.hub.toast_popups()[index];
    s.rig.node(&format!("bingux-toast#{}", popup.0))
}

/// What was written to `key` of `node`, in order: the value, and the duration when the write was timed.
fn writes(s: &Setup, node: Nid, key: &str) -> Vec<(f64, Option<f64>)> {
    s.rig
        .comp
        .ops()
        .into_iter()
        .filter_map(|op| match op {
            TxOp::Set {
                node: n,
                key: k,
                value: MirrorValue::Double(value),
                seconds,
                ..
            } if n == node.0 && k == key => Some((value, seconds)),
            _ => None,
        })
        .collect()
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-3
}

/// Takes turns until `count` toasts have had their first picture written. The hub starts an entrance and measures a card with that
/// picture, which a root paces on the machine's clock: on a busy machine the rig's few milliseconds are not enough for it.
fn wait_drawn(s: &mut Setup, count: usize) {
    let drawn = s.rig.until(Duration::from_secs(10), |rig| {
        rig.comp
            .ops()
            .iter()
            .filter_map(|op| match op {
                TxOp::Set { node, key, .. } if key == "pixels" => Some(*node),
                _ => None,
            })
            .collect::<std::collections::BTreeSet<_>>()
            .len()
            >= count
    });
    assert!(drawn, "{count} toasts were drawn");
}

#[test]
fn a_toast_is_made_past_the_right_edge_and_slides_in_with_its_first_picture() {
    let mut s = setup();
    s.hub.received(message(1, "Hello"), 0, s.rig.now);
    s.rig.advance(Duration::from_millis(50));
    let node = toast_node(&s, 0);
    // The card's place is the left edge of its clip group, which is 396 px wide: it is made 396 px right of it, wholly outside.
    let x = writes(&s, node, "x");
    assert_eq!(x.first(), Some(&(396.0, None)), "{x:?}");
    let slides: Vec<_> = x.iter().filter(|(_, seconds)| seconds.is_some()).collect();
    assert_eq!(slides.len(), 1, "one slide: {x:?}");
    assert!(
        x.last().is_some_and(|(_, seconds)| seconds.is_some()),
        "no write of the place ends the slide when the card is measured: {x:?}"
    );
    assert!(
        near(slides[0].0, 0.0) && near(slides[0].1.unwrap_or(0.0), 0.42),
        "{x:?}"
    );
    let opacity = writes(&s, node, "opacity");
    assert!(
        near(opacity[0].0, 0.65) && opacity[0].1.is_none(),
        "{opacity:?}"
    );
    assert!(
        opacity
            .iter()
            .any(|(v, seconds)| near(*v, 1.0) && seconds.is_some_and(|d| near(d, 0.42))),
        "{opacity:?}"
    );
    // The slide starts with the picture it plays on, not before it.
    let ops = s.rig.comp.ops();
    let picture = ops
        .iter()
        .position(
            |op| matches!(op, TxOp::Set { node: n, key, .. } if *n == node.0 && key == "pixels"),
        )
        .expect("a picture was written");
    let slide = ops
        .iter()
        .position(|op| matches!(op, TxOp::Set { node: n, key, seconds: Some(_), .. } if *n == node.0 && key == "x"))
        .expect("the slide was played");
    assert!(
        picture < slide,
        "the first picture ({picture}) comes before the slide ({slide})"
    );
    assert!(s.rig.warnings().is_empty(), "{:?}", s.rig.warnings());
}

#[test]
fn a_toast_whose_first_picture_is_refused_once_still_appears_and_slides_in() {
    let mut s = setup();
    s.rig.stage().refuse_pixels = usize::MAX;
    s.hub.received(message(1, "Hello"), 0, s.rig.now);
    s.rig.advance(Duration::from_millis(10));
    let node = toast_node(&s, 0);
    assert!(
        writes(&s, node, "x")
            .iter()
            .all(|(_, seconds)| seconds.is_none()),
        "no slide plays without a picture"
    );
    assert!(
        s.rig.shell.next_wake().is_some(),
        "the shell asks to be woken to write the picture again"
    );
    s.rig.stage().refuse_pixels = 0;
    s.rig.advance(Duration::from_millis(200));
    let x = writes(&s, node, "x");
    assert!(
        x.iter()
            .any(|(v, seconds)| near(*v, 0.0) && seconds.is_some_and(|d| near(d, 0.42))),
        "the slide began with the retried picture: {x:?}"
    );
    let opacity = writes(&s, node, "opacity");
    assert!(
        opacity
            .iter()
            .any(|(v, seconds)| near(*v, 1.0) && seconds.is_some()),
        "and the card fades in: {opacity:?}"
    );
}

#[test]
fn a_toast_whose_slide_the_compositor_cannot_play_is_shown_at_its_place() {
    let mut s = setup();
    s.rig.stage().refuse_timed = true;
    s.hub.received(message(1, "Hello"), 0, s.rig.now);
    s.rig.advance(Duration::from_millis(50));
    let node = toast_node(&s, 0);
    let x = writes(&s, node, "x");
    assert_eq!(
        x.last().map(|(v, _)| *v),
        Some(0.0),
        "the end value lands at once: {x:?}"
    );
    assert_eq!(s.rig.comp.number(node.0, "opacity"), 1.0);
}

#[test]
fn a_press_on_a_toast_that_is_sliding_in_stops_it_where_it_is_drawn_and_the_swipe_goes_on_from_there()
 {
    let mut s = setup();
    s.hub.received(message(1, "Hello"), 0, s.rig.now);
    s.rig.advance(Duration::from_millis(50));
    let (key, node) = (s.hub.toast_keys()[0].clone(), toast_node(&s, 0));
    let at = Instant::now();
    let drawn = s.hub.shown_x(&key, at).expect("the toast");
    assert!(
        drawn > 1524.0 + 1.0 && drawn < 1524.0 + 395.0,
        "a moment into a 420 ms slide it is part of the way: {drawn}"
    );
    s.hub
        .command(Cmd::Swipe(key.clone(), Swipe::Pressed), true, at);
    s.rig.turn();
    let x = writes(&s, node, "x");
    let held = x.last().expect("a write");
    assert!(
        near(held.0, drawn - 1524.0) && held.1.is_none(),
        "stopped where it is drawn: {held:?} for {drawn}"
    );
    // The card is told how far it is held, so that the pointer is measured from there. The pointer pulls it back 10 px: it was
    // let go nearer its place than it was taken, so it goes back (a swipe is a dismissal only when it ends past 48 px and not
    // nearer the place than it began).
    s.hub.command(
        Cmd::Swipe(key.clone(), Swipe::Moved((drawn - 1524.0 - 10.0) as f32)),
        true,
        at,
    );
    s.rig.turn();
    let moved = *writes(&s, node, "x").last().expect("a write");
    assert!(
        near(moved.0, drawn - 1524.0 - 10.0) && moved.1.is_none(),
        "{moved:?}"
    );
    // Let go: the card slides back from where it is, over the same time.
    s.hub
        .command(Cmd::Swipe(key.clone(), Swipe::Released), true, at);
    s.rig.turn();
    let back = *writes(&s, node, "x").last().expect("a write");
    assert!(
        near(back.0, 0.0) && back.1.is_some_and(|d| near(d, 0.42)),
        "{back:?}"
    );
    assert_eq!(s.hub.toast_keys(), [key]);
}

#[test]
fn the_close_button_slides_a_toast_out_and_the_others_move_up_only_when_it_is_gone() {
    let mut s = setup();
    s.hub.received(message(1, "First"), 0, s.rig.now);
    s.rig.advance(Duration::from_millis(50));
    s.hub.received(message(2, "Second"), 1, s.rig.now);
    s.rig.advance(Duration::from_millis(50));
    let newest = s.hub.toast_keys()[0].clone();
    let (top, below) = (toast_node(&s, 0), toast_node(&s, 1));
    let moves_before = writes(&s, below, "y").len();
    s.hub.command(Cmd::Dismiss(newest.clone()), true, s.rig.now);
    s.rig.turn();
    let x = writes(&s, top, "x");
    let out = x.last().expect("a write");
    assert!(
        near(out.0, 396.0) && out.1.is_some_and(|d| near(d, 0.42)),
        "slides out past the clip: {out:?}"
    );
    assert!(
        s.hub.toast_keys().contains(&newest),
        "it is archived when it has gone, not before"
    );
    assert_eq!(
        writes(&s, below, "y").len(),
        moves_before,
        "the card below stays while it slides out"
    );
    let at = s.rig.now + Duration::from_millis(430);
    s.rig.now = at;
    s.hub.advance(at);
    s.rig.advance(Duration::from_millis(50));
    assert!(
        !s.hub.toast_keys().contains(&newest),
        "archived once it had slid out"
    );
    assert_eq!(s.hub.count(), 2, "both cards are in the history");
    let y = writes(&s, below, "y");
    // The node's y is in its clip group, whose top is the column's top: the toast at the top is at 0.
    assert!(
        y.len() > moves_before
            && y.last()
                .is_some_and(|(v, d)| near(*v, 0.0) && d.is_some_and(|d| near(d, 0.26))),
        "{y:?}"
    );
    assert!(s.backend.outs.borrow().contains(&Out::Archived));
}

#[test]
fn a_press_on_a_toast_that_is_sliding_out_takes_the_dismissal_back() {
    let mut s = setup();
    s.hub.received(message(1, "Hello"), 0, s.rig.now);
    s.rig.advance(Duration::from_millis(500));
    wait_drawn(&mut s, 1);
    let (key, node) = (s.hub.toast_keys()[0].clone(), toast_node(&s, 0));
    // The hub starts a card's entrance when its first picture is painted, on the machine's clock, which the rig's is not: a moment
    // a second ahead of that clock is after the entrance, whatever the machine was doing.
    let t0 = Instant::now() + Duration::from_secs(1);
    s.hub.command(Cmd::Dismiss(key.clone()), true, t0);
    s.rig.turn();
    let at = t0 + Duration::from_millis(100);
    let drawn = s.hub.shown_x(&key, at).expect("the toast");
    assert!(
        drawn > 1524.0 + 1.0 && drawn < 1524.0 + 395.0,
        "part of the way out: {drawn}"
    );
    s.hub
        .command(Cmd::Swipe(key.clone(), Swipe::Pressed), true, at);
    s.hub
        .command(Cmd::Swipe(key.clone(), Swipe::Released), true, at);
    s.rig.turn();
    let back = *writes(&s, node, "x").last().expect("a write");
    assert!(
        near(back.0, 0.0) && back.1.is_some(),
        "it slides back to its place: {back:?}"
    );
    let later = t0 + Duration::from_millis(700);
    s.rig.now = later;
    s.hub.advance(later);
    assert_eq!(
        s.hub.toast_keys(),
        [key],
        "the dismissal was taken back: the toast is still on screen"
    );
    assert!(!s.backend.outs.borrow().contains(&Out::Archived));
}

#[test]
fn a_swipe_past_the_distance_dismisses_from_where_it_was_let_go() {
    let mut s = setup();
    s.hub.received(message(1, "Hello"), 0, s.rig.now);
    s.rig.advance(Duration::from_millis(500));
    wait_drawn(&mut s, 1);
    let (key, node) = (s.hub.toast_keys()[0].clone(), toast_node(&s, 0));
    let t0 = Instant::now() + Duration::from_secs(1);
    s.hub
        .command(Cmd::Swipe(key.clone(), Swipe::Pressed), true, t0);
    s.hub
        .command(Cmd::Swipe(key.clone(), Swipe::Moved(60.0)), true, t0);
    s.hub
        .command(Cmd::Swipe(key.clone(), Swipe::Released), true, t0);
    s.rig.turn();
    let out = *writes(&s, node, "x").last().expect("a write");
    assert!(
        near(out.0, 396.0 + 60.0) && out.1.is_some_and(|d| near(d, 0.42)),
        "out from 60 px, to 396 px past that: {out:?} of {:?}",
        writes(&s, node, "x")
    );
    assert_eq!(
        s.hub.toast_keys(),
        std::slice::from_ref(&key),
        "archived when it is gone"
    );
    let at = t0 + Duration::from_millis(430);
    s.rig.now = at;
    s.hub.advance(at);
    assert!(s.hub.toast_keys().is_empty());
    assert_eq!(s.hub.count(), 1);
}

#[test]
fn a_toast_that_arrives_before_there_is_an_output_is_made_when_one_comes() {
    let mut s = setup();
    s.backend.no_output.set(true);
    s.hub.received(message(1, "Early"), 0, s.rig.now);
    s.rig.advance(Duration::from_millis(50));
    assert!(
        s.rig.shell.open_popups().is_empty(),
        "nowhere to put it yet"
    );
    assert_eq!(
        s.hub.toast_keys().len(),
        1,
        "the notification is a toast in the model all the same"
    );
    s.backend.no_output.set(false);
    s.hub.outputs_changed(s.rig.now);
    s.rig.advance(Duration::from_millis(50));
    assert_eq!(
        s.rig.shell.open_popups().len(),
        1,
        "the toast is on screen once an output is there"
    );
    let rect = s
        .rig
        .shell
        .popup_rect(s.rig.shell.open_popups()[0])
        .expect("a rectangle");
    assert_eq!((rect.x, rect.y), (1524.0, 40.0));
}
