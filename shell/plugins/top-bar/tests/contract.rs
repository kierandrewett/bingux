//! Contract tests of the bar's popup host on Gnoblin's test compositor: where a card goes under its control, that pressing the
//! control again closes it, that a second card replaces the first, and what the plugin tells the rest of the shell.
#![allow(clippy::type_complexity)]
#[path = "../../../host/tests/support/mod.rs"]
mod support;

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use bingux_shell_host::Rect;
use bingux_shell_panes::tooltip::{self, Place};
use bingux_shell_top_bar::layout::Align;
use bingux_shell_top_bar::model::Panel;
use bingux_shell_top_bar::popups::{Card, Notify, Popups};
use bingux_ui::desktop::AnchorRect;
use bingux_ui::embed::view::{IntoElement, rect};
use support::Rig;

#[derive(Default)]
struct Told {
    log: RefCell<Vec<String>>,
}

impl Notify for Told {
    fn opened(&self, panel: Panel) {
        self.log.borrow_mut().push(format!("opened {panel:?}"));
    }

    fn closed(&self, panel: Panel) {
        self.log.borrow_mut().push(format!("closed {panel:?}"));
    }
}

fn setup() -> (Rig, Rc<Popups>, Rc<Told>) {
    let mut rig = Rig::new(&[(10, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0)]);
    rig.start();
    let told = Rc::new(Told::default());
    let popups = Popups::new(told.clone());
    popups.place(Place {
        handle: rig.shell.handle(),
        connector: "DP-1".to_owned(),
        output: Rect::new(0.0, 0.0, 1920.0, 1080.0),
    });
    (rig, popups, told)
}

fn card(panel: Panel, anchor: Rect, size: (f64, f64), align: Align) -> Card {
    Card {
        panel,
        name: "test",
        anchor,
        size,
        align,
        root: Box::new(|| rect().into_element()),
        keyboard: true,
        on_escape: None,
    }
}

#[test]
fn a_card_opens_under_its_control_right_aligned_and_closes_when_asked_again() {
    let (mut rig, popups, told) = setup();
    let more = Rect::new(1700.0, 0.0, 48.0, 32.0);
    popups.toggle(card(Panel::Overflow, more, (240.0, 120.0), Align::Right));
    rig.advance(Duration::from_millis(20));
    let open = rig.shell.open_popups();
    assert_eq!(open.len(), 1);
    let placed = rig.shell.popup_rect(open[0]).expect("a rectangle");
    // Its right edge is the control's, 8 px under the bar.
    assert_eq!(
        (placed.x, placed.y, placed.width, placed.height),
        (1508.0, 40.0, 240.0, 120.0)
    );
    assert!(popups.is_open(Panel::Overflow));

    popups.toggle(card(Panel::Overflow, more, (240.0, 120.0), Align::Right));
    rig.advance(Duration::from_millis(400));
    assert!(rig.shell.open_popups().is_empty());
    assert_eq!(*told.log.borrow(), ["opened Overflow", "closed Overflow"]);
    assert!(rig.warnings().is_empty(), "{:?}", rig.warnings());
}

#[test]
fn a_calendar_is_centred_under_the_clock_and_a_second_card_replaces_it() {
    let (mut rig, popups, told) = setup();
    let clock = Rect::new(900.0, 0.0, 120.0, 32.0);
    popups.toggle(card(Panel::Calendar, clock, (384.0, 600.0), Align::Centre));
    rig.advance(Duration::from_millis(20));
    let open = rig.shell.open_popups();
    let placed = rig.shell.popup_rect(open[0]).expect("a rectangle");
    assert_eq!(
        (placed.x, placed.y),
        (768.0, 40.0),
        "centred on the clock, 8 px under it"
    );

    popups.toggle(card(
        Panel::Metrics,
        Rect::new(1500.0, 0.0, 140.0, 32.0),
        (520.0, 400.0),
        Align::Right,
    ));
    rig.advance(Duration::from_millis(400));
    assert!(popups.is_open(Panel::Metrics) && !popups.is_open(Panel::Calendar));
    assert_eq!(
        *told.log.borrow(),
        ["opened Calendar", "closed Calendar", "opened Metrics"]
    );
}

#[test]
fn a_card_that_does_not_fit_is_kept_inside_the_output() {
    let (mut rig, popups, _) = setup();
    let edge = Rect::new(1872.0, 0.0, 48.0, 32.0);
    popups.toggle(card(Panel::Overflow, edge, (300.0, 100.0), Align::Right));
    rig.advance(Duration::from_millis(20));
    let open = rig.shell.open_popups();
    let placed = rig.shell.popup_rect(open[0]).expect("a rectangle");
    assert_eq!(placed.x + placed.width, 1912.0, "8 px from the right edge");
}

#[test]
fn a_tooltip_hangs_centred_8_px_under_its_control_and_stays_8_px_inside_the_output() {
    let output = Rect::new(0.0, 0.0, 1920.0, 1080.0);
    let bell = AnchorRect {
        x: 1872.0,
        y: 0.0,
        width: 48.0,
        height: 32.0,
    };
    let at = tooltip::position(&output, bell, (220.0, 62.0), false);
    assert_eq!(
        at,
        (1692.0, 40.0),
        "the bubble is 220 by 62, kept 8 px inside the right edge"
    );
    let search = AnchorRect {
        x: 0.0,
        y: 0.0,
        width: 48.0,
        height: 32.0,
    };
    let at = tooltip::position(&output, search, (100.0, 40.0), false);
    assert_eq!(at.0, 8.0);
    // A second output starts at its own origin.
    let second = Rect::new(1920.0, 0.0, 1280.0, 720.0);
    let at = tooltip::position(&second, search, (100.0, 40.0), false);
    assert_eq!(at, (1928.0, 40.0));
}
