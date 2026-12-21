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

use bingux_shell_host::{Caps, Rect};
use bingux_shell_notifications::hub::{Backend, Hub, Out};
use bingux_shell_notifications::model::Incoming;
use bingux_ui::embed::Appearance;
use support::Rig;

#[derive(Default)]
struct Fake {
    outs: RefCell<Vec<Out>>,
    invoked: RefCell<Vec<(u32, String)>>,
    dismissed: RefCell<Vec<u32>>,
    wake: RefCell<Option<Instant>>,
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
        Some(Rect::new(0.0, 0.0, 1920.0, 1080.0))
    }

    fn wake_at(&self, at: Option<Instant>) {
        *self.wake.borrow_mut() = at;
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
    let mut appearance = Appearance::default();
    appearance.reduced_motion = false;
    let hub = Hub::new("test", backend.clone(), appearance);
    rig.start();
    let caps: Caps = rig.shell.caps();
    hub.install(rig.shell.handle(), &caps);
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

#[test]
fn clear_all_removes_the_cards_and_tells_the_senders() {
    let mut s = setup();
    s.hub.received(message(1, "One"), 0, s.rig.now);
    s.hub.received(message(2, "Two"), 1, s.rig.now);
    s.hub.dismiss_all(s.rig.now);
    assert_eq!(s.hub.count(), 0);
    let mut told = s.backend.dismissed.borrow().clone();
    told.sort_unstable();
    assert_eq!(told, [1, 2]);
}
