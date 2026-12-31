//! How many turns a menu takes from the press its opener hears to the first picture of its card.
//!
//! A plugin's menu is a small opener root that hears the press and asks for the card (`Overlays::show_desk_menu`); the host's popup
//! backend makes the card's node and draws it. The user sees the card on the first frame after its picture is written, so what a
//! menu costs the user, apart from the machine's load, is the turns and the waits between the press and that picture: each turn
//! the opener or the host leaves to a timer is a wait of at least a millisecond, and a root that paces its frames is a wait of a
//! frame. These tests count both with the clock of the rig and the host's own `next_wake`, which do not depend on how busy the
//! machine is.
//!
//! Run with `--features embed`.
#![cfg(feature = "embed")]
mod support;

use std::rc::Rc;
use std::time::{Duration, Instant};

use bingux_shell_host::embed::{EmbedContent, EmbedPopups, menu_look};
use bingux_shell_host::{Anchor, Attach, Band, Content, Curve, PopupMotion, Size, SurfaceSpec};
use bingux_ui::desktop::{
    AnchorRect, DeskMenu, DeskMenuAt, desk_menu, desk_menu_item, desk_menu_separator,
};
use bingux_ui::embed::view::{
    Component, ContainerSizeExt, Event, EventHandlersExt, IntoElement, PointerEventData, State,
    WritableUtils, rect, use_side_effect_with_deps, use_state,
};
use bingux_ui::embed::{Appearance, PointerButton};
use bingux_ui::prelude::use_overlays;
use support::Rig;

const DP1: u64 = 10;

/// The opener root of a plugin's menu: a press on it shows the menu (`dock/src/popups.rs`, `OpenMenu`).
#[derive(Clone)]
struct OpenMenu {
    at: DeskMenuAt,
    menu: State<DeskMenu>,
}

impl PartialEq for OpenMenu {
    fn eq(&self, other: &Self) -> bool {
        self.at == other.at && self.menu == other.menu
    }
}

impl Component for OpenMenu {
    fn render(&self) -> impl IntoElement {
        let overlays = use_overlays();
        let at = self.at;
        let menu = self.menu.read().clone();
        let mut shown = use_state(|| false);
        use_side_effect_with_deps(&menu, move |menu: &DeskMenu| {
            if shown() {
                overlays.show_desk_menu(at, menu.clone());
            }
        });
        let first = menu.clone();
        rect()
            .expanded()
            .on_pointer_down(move |event: Event<PointerEventData>| {
                event.stop_propagation();
                shown.set(true);
                overlays.show_desk_menu(at, first.clone());
            })
    }
}

fn bar_spec() -> SurfaceSpec {
    SurfaceSpec::new(
        "bar",
        Band::Top,
        Anchor::TOP_BAR,
        Size {
            width: 0,
            height: 32,
        },
    )
}

fn fade() -> PopupMotion {
    PopupMotion {
        seconds: 0.16,
        curve: Curve::OutCubic,
        slide: 0.0,
        close: None,
    }
}

fn rows() -> Vec<bingux_ui::desktop::DeskMenuItem> {
    vec![
        desk_menu_item("Open", |()| {}),
        desk_menu_item("Rename", |()| {}),
        desk_menu_item("Change colour", |()| {}),
        desk_menu_separator(),
        desk_menu_item("Ungroup", |()| {}),
    ]
}

/// What the turns between the press and the first picture of the card were.
#[derive(Debug)]
struct Opening {
    /// Pumps of the shell, each one a turn of the plugin thread.
    turns: usize,
    /// How long the shell would have slept between those turns, by its own `next_wake` (the sum of every gap to the next wake that
    /// was more than the 2 ms a turn is early by).
    waits: Duration,
}

/// Makes an opener root like the dock's, presses it as `Menus::start` does, and takes turns until the card has a picture.
fn opening(menu_at: impl Fn(&Attach) -> DeskMenuAt) -> Opening {
    let mut rig = Rig::new(&[(DP1, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0)]);
    let stash: Rc<std::cell::RefCell<Option<Attach>>> = Rc::default();
    let seen = stash.clone();
    rig.shell.add_surface(
        bar_spec(),
        Box::new(move |attach: &Attach| {
            *seen.borrow_mut() = Some(attach.clone());
            Box::new(EmbedContent::new(
                rect,
                (attach.output.width as f32, 32.0),
                attach.output.scale,
                Appearance::default(),
            ))
        }),
    );
    rig.start();
    rig.turn();
    // Whatever the first root of the process costs (fonts, the text engine) is not what a menu costs: one menu warms them.
    let attach = stash.borrow().clone().expect("the bar was attached");
    let popups = EmbedPopups::new(attach.handle.clone(), menu_look, Some(fade()));
    let at = menu_at(&attach);
    let menu = State::create_global(desk_menu(rows()).name("Menu"));
    let opener = OpenMenu { at, menu };
    let mut root = EmbedContent::new(
        move || opener.clone(),
        (8.0, 8.0),
        1.0,
        Appearance::default(),
    );
    popups.bind(root.id(), &attach);
    root.root_mut().set_popup_backend(Rc::new(popups.clone()));
    root.set_waker(rig.shell.waker());
    // As `Menus::start` presses the opener: straight on the toolkit's root, which hears the right button.
    root.root_mut().pointer_move(4.0, 4.0);
    root.root_mut().pointer_down(4.0, 4.0, PointerButton::Right);
    root.root_mut().pointer_up(4.0, 4.0, PointerButton::Right);
    let mut turns = 0;
    let mut waits = Duration::ZERO;
    let started = Instant::now();
    loop {
        // The dock ticks the root when its own turn runs, and the plugin thread runs a turn when something is due or woken.
        rig.now = Instant::now();
        if root
            .next_frame_due()
            .is_some_and(|due| due <= rig.now + Duration::from_millis(2))
        {
            root.tick(rig.now);
        }
        rig.stage().sync();
        rig.shell.pump(rig.now);
        rig.stage().sync();
        turns += 1;
        let cards: Vec<_> = rig
            .shell
            .open_popups()
            .iter()
            .filter_map(|id| rig.shell.popup_node(*id))
            .collect();
        let written = cards
            .into_iter()
            .any(|node| rig.stage().picture_writes(node) > 0);
        if written {
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "the card never had a picture"
        );
        let due = [root.next_frame_due(), rig.shell.next_wake()]
            .into_iter()
            .flatten()
            .min();
        if let Some(due) = due {
            let wait = due.saturating_duration_since(Instant::now());
            if wait > Duration::from_millis(2) {
                waits += wait;
            }
            std::thread::sleep(wait);
        } else {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    Opening { turns, waits }
}

fn anchor() -> AnchorRect {
    AnchorRect {
        x: 600.0,
        y: 980.0,
        width: 72.0,
        height: 72.0,
    }
}

#[test]
fn a_menu_over_a_tile_has_its_first_picture_in_the_turn_after_the_press() {
    let _ = opening(|_| DeskMenuAt::Above(anchor()));
    let found = opening(|_| DeskMenuAt::Above(anchor()));
    println!("menu-first-picture above: {found:?}");
    assert!(found.turns <= 4, "{found:?}");
    assert!(found.waits <= Duration::from_millis(40), "{found:?}");
}

#[test]
fn a_menu_at_a_point_has_its_first_picture_in_the_turn_after_the_press() {
    let _ = opening(|_| DeskMenuAt::Point((300.0, 200.0)));
    let found = opening(|_| DeskMenuAt::Point((300.0, 200.0)));
    println!("menu-first-picture point: {found:?}");
    assert!(found.turns <= 4, "{found:?}");
    assert!(found.waits <= Duration::from_millis(40), "{found:?}");
}
