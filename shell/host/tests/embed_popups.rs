//! Contract tests of the embed popups: where a popup that a bingux-ui root asks for goes on the output.
//!
//! Run with `--features embed`.
#![cfg(feature = "embed")]
mod support;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use bingux_shell_host::embed::{EmbedContent, EmbedPopups};
use bingux_shell_host::{
    Anchor, Attach, Band, Button, Caps, Content, Curve, Damage, Factory, Frame, Input, Look, Nid,
    PopupMotion, Size, SurfaceSpec,
};
use bingux_ui::desktop::{DeskMenuAt, desk_menu, desk_menu_item};
use bingux_ui::embed::Appearance;
use bingux_ui::embed::view::{
    Component, ContainerSizeExt, Event, EventHandlersExt, IntoElement, PointerEventData, rect,
};
use bingux_ui::prelude::{menu_item, use_overlays};
use gnoblin_tree_client::tree_mirror::{MirrorValue, TxOp};
use support::Rig;

const DP1: u64 = 10;

/// A page that opens a menu at the pointer when it is pressed.
#[derive(PartialEq, Clone)]
struct Page;

impl Component for Page {
    fn render(&self) -> impl IntoElement {
        let overlays = use_overlays();
        rect()
            .expanded()
            .on_pointer_down(move |event: Event<PointerEventData>| {
                let at = event.global_location();
                overlays.show_menu(
                    (at.x as f32, at.y as f32),
                    vec![
                        menu_item("Copy the whole element", |()| {}),
                        menu_item("Properties", |()| {}),
                    ],
                );
            })
    }
}

/// A page that opens the desktop's menu at the pointer when it is pressed: the card the toolkit says how to reveal.
#[derive(PartialEq, Clone)]
struct DeskPage;

impl Component for DeskPage {
    fn render(&self) -> impl IntoElement {
        let overlays = use_overlays();
        rect()
            .expanded()
            .on_pointer_down(move |event: Event<PointerEventData>| {
                let at = event.global_location();
                overlays.show_desk_menu(
                    DeskMenuAt::Point((at.x as f32, at.y as f32)),
                    desk_menu(vec![
                        desk_menu_item("Open", |()| {}),
                        desk_menu_item("Properties", |()| {}),
                    ]),
                );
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

fn rect_of(rig: &Rig, node: Nid) -> (f64, f64, f64, f64) {
    let n = |key| rig.comp.number(node.0, key);
    (n("x"), n("y"), n("width"), n("height"))
}

#[test]
fn a_popup_asked_for_after_the_output_changed_its_mode_stays_inside_the_new_size() {
    let mut rig = Rig::new(&[(DP1, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0)]);
    rig.shell.add_surface(
        bar_spec(),
        Box::new(|attach: &Attach| {
            let popups = EmbedPopups::new(attach.handle.clone(), |_, _| Look::default(), None);
            let mut content = EmbedContent::new(
                || Page.into_element(),
                (attach.output.width as f32, 32.0),
                attach.output.scale,
                Appearance::default(),
            );
            popups.bind(content.id(), attach);
            content
                .root_mut()
                .set_popup_backend(std::rc::Rc::new(popups.clone()));
            Box::new(content)
        }),
    );
    rig.start();
    rig.turn();
    let bar = rig.node("bar DP-1");

    // The mode changes after the bar was made, as the session's does after the plugins start.
    rig.comp
        .external_set(DP1, "width", MirrorValue::Double(1280.0));
    rig.turn();
    rig.advance(Duration::from_millis(100));
    assert_eq!(rect_of(&rig, bar).2, 1280.0, "the bar follows the new mode");

    rig.comp.pointer(bar.0, "move", 1270.0, 10.0, 0);
    rig.comp.pointer(bar.0, "press", 1270.0, 10.0, 0x110);
    rig.comp.pointer(bar.0, "release", 1270.0, 10.0, 0x110);
    assert!(rig.until(UP, |rig| !rig.shell.open_popups().is_empty()));
    let open = rig.shell.open_popups();
    assert_eq!(open.len(), 1, "the menu opened");
    let placed = rig.shell.popup_rect(open[0]).expect("a rectangle");
    assert!(placed.width > 50.0, "a card: {placed:?}");
    assert!(
        placed.x + placed.width <= 1280.0,
        "the card ends inside the 1280 px output, not the old 1920 px one: {placed:?}"
    );
    assert_eq!(rig.warnings(), Vec::<String>::new());
}

/// One frame of the shell's clock.
const FRAME: Duration = Duration::from_millis(16);

/// How long a card may take to come up before the test says it never did: the clock moves with the machine's, so on a busy machine
/// this is what a user would call a hang, not a number of turns.
const UP: Duration = Duration::from_secs(10);

/// Where the next tick of a card makes the pointer move in it, as input that arrives in the turn the opener goes.
type Stir = Rc<Cell<Option<(f64, f64)>>>;

/// A card's content with a lever: when the test pulls it, the card hears the pointer move at the start of its next tick, as it
/// would from a compositor event that reached it in the same turn as the one that dropped its opener.
struct Stirred {
    inner: Box<dyn Content>,
    stir: Stir,
}

impl Content for Stirred {
    fn resize(&mut self, width: f64, height: f64, scale: f64, caps: &Caps) {
        self.inner.resize(width, height, scale, caps);
    }

    fn input(&mut self, input: &Input) {
        self.inner.input(input);
    }

    fn tick(&mut self, now: std::time::Instant) {
        if let Some((x, y)) = self.stir.take() {
            self.inner.input(&Input::PointerMove { x, y });
        }
        self.inner.tick(now);
    }

    fn next_frame_due(&self) -> Option<std::time::Instant> {
        self.inner.next_frame_due()
    }

    fn render(&mut self, frame: &mut Frame) -> Damage {
        self.inner.render(frame)
    }

    fn set_waker(&mut self, waker: bingux_shell_host::Waker) {
        self.inner.set_waker(waker);
    }
}

/// The popups of a surface of a plugin: with the lever on every card.
fn popups_of(attach: &Attach, motion: Option<PopupMotion>, stir: &Stir) -> EmbedPopups {
    let popups = EmbedPopups::new(attach.handle.clone(), |_, _| Look::default(), motion);
    let stir = Rc::clone(stir);
    popups.set_wrap(move |inner| {
        Box::new(Stirred {
            inner,
            stir: Rc::clone(&stir),
        })
    });
    popups
}

/// A bar whose page opens a menu where it is pressed, with the popups a surface of a plugin makes.
fn page_bar(motion: Option<PopupMotion>, stir: &Stir) -> Factory {
    let stir = Rc::clone(stir);
    Box::new(move |attach: &Attach| {
        let popups = popups_of(attach, motion, &stir);
        let mut content = EmbedContent::new(
            || Page.into_element(),
            (attach.output.width as f32, 32.0),
            attach.output.scale,
            Appearance::default(),
        );
        popups.bind(content.id(), attach);
        content
            .root_mut()
            .set_popup_backend(Rc::new(popups.clone()));
        Box::new(content)
    })
}

fn fade() -> PopupMotion {
    PopupMotion {
        seconds: 0.2,
        curve: Curve::OutCubic,
        slide: 0.0,
        close: None,
    }
}

/// Presses the bar where a menu opens, and runs the turns until the card is up.
fn open_menu_on_bar(rig: &mut Rig, bar: Nid) -> Nid {
    rig.comp.pointer(bar.0, "move", 100.0, 10.0, 0);
    rig.comp.pointer(bar.0, "press", 100.0, 10.0, 0x110);
    rig.comp.pointer(bar.0, "release", 100.0, 10.0, 0x110);
    assert!(
        rig.until(UP, |rig| !rig.shell.open_popups().is_empty()),
        "the menu came up"
    );
    let open = rig.shell.open_popups();
    assert_eq!(open.len(), 1, "the menu opened");
    rig.shell.popup_node(open[0]).expect("the card's node")
}

/// Moves the pointer over the card's first row, so the row is lit.
fn hover_first_row(rig: &mut Rig, card: Nid) {
    rig.comp.pointer(card.0, "move", 30.0, 20.0, 0);
    rig.advance(FRAME);
}

/// The failures the toolkit's guard caught on this test's thread since the log held `since` failures
/// ([`bingux_ui::resilience::error_count`]): a handler or a render that touched what its opener took with it.
///
/// The log is the process's, and the tests of a binary run in parallel, a thread each, and the guard records the panic of a failed
/// assertion as well. A test that read the whole log would fail on the failure of the test beside it, and one that cleared the log
/// would take away what that test is about to read: each reads its own thread's failures, counted from where it started.
fn caught(since: u64) -> Vec<String> {
    let thread = std::thread::current();
    let mine = thread.name().unwrap_or("<unnamed>");
    bingux_ui::resilience::recent_errors()
        .into_iter()
        .filter(|record| record.id > since && record.thread == mine)
        .map(|record| format!("{}: {}", record.component, record.message))
        .collect()
}

/// The turns after the opener went: the card is still on the shell for its fade, is woken, and hears the pointer move.
fn turns_after_the_opener_went(rig: &mut Rig, stir: &Stir) {
    stir.set(Some((30.0, 60.0)));
    for _ in 0..30 {
        rig.shell.waker().wake();
        rig.advance(FRAME);
    }
}

#[test]
fn a_popup_whose_opener_root_the_compositor_removed_is_closed_and_never_runs_again() {
    let mut rig = Rig::new(&[(DP1, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0)]);
    let stir = Stir::default();
    rig.shell
        .add_surface(bar_spec(), page_bar(Some(fade()), &stir));
    rig.start();
    rig.turn();
    let bar = rig.node("bar DP-1");
    let card = open_menu_on_bar(&mut rig, bar);
    hover_first_row(&mut rig, card);
    let since = bingux_ui::resilience::error_count();

    // The node goes: the shell gives the surface's slot up, and with it the root the menu grew from.
    rig.comp.destroy(bar.0);
    turns_after_the_opener_went(&mut rig, &stir);
    assert_eq!(
        caught(since),
        Vec::<String>::new(),
        "the card read nothing its opener took with it"
    );
    assert!(
        rig.shell.open_popups().is_empty(),
        "a menu does not outlive the root that opened it"
    );
}

/// A root a plugin holds itself (a dock's menu root) is dropped while its menu is up or fading, and the shell goes on turning.
fn the_opener_a_plugin_holds_is_dropped(close_first: bool) {
    let mut rig = Rig::new(&[(DP1, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0)]);
    let stash: Rc<RefCell<Option<Attach>>> = Rc::default();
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
    let attach = stash.borrow().clone().expect("the bar was attached");
    let stir = Stir::default();
    let popups = popups_of(&attach, Some(fade()), &stir);
    let mut opener = EmbedContent::new(
        || Page.into_element(),
        (400.0, 300.0),
        1.0,
        Appearance::default(),
    );
    popups.bind(opener.id(), &attach);
    opener.root_mut().set_popup_backend(Rc::new(popups.clone()));
    opener.set_waker(rig.shell.waker());
    opener.input(&Input::PointerMove { x: 100.0, y: 10.0 });
    opener.input(&Input::PointerButton {
        x: 100.0,
        y: 10.0,
        button: Button::Left,
        pressed: true,
    });
    opener.tick(rig.now);
    assert!(
        rig.until(UP, |rig| !rig.shell.open_popups().is_empty()),
        "the menu came up"
    );
    let open = rig.shell.open_popups();
    assert_eq!(open.len(), 1, "the menu opened");
    let card = rig.shell.popup_node(open[0]).expect("the card's node");
    hover_first_row(&mut rig, card);
    let since = bingux_ui::resilience::error_count();

    if close_first {
        rig.shell.handle().close_popup(open[0]);
        rig.advance(FRAME);
    }
    drop(opener);
    turns_after_the_opener_went(&mut rig, &stir);
    assert_eq!(
        caught(since),
        Vec::<String>::new(),
        "the card read nothing its opener took with it"
    );
    assert!(rig.shell.open_popups().is_empty());
}

#[test]
fn a_menu_is_closed_with_the_root_a_plugin_holds_that_opened_it() {
    the_opener_a_plugin_holds_is_dropped(false);
}

#[test]
fn a_card_that_is_fading_out_never_runs_again_once_the_root_that_opened_it_is_dropped() {
    the_opener_a_plugin_holds_is_dropped(true);
}

#[test]
fn dismissing_a_backend_puts_its_popups_away_as_an_outside_click_does() {
    let mut rig = Rig::new(&[(DP1, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0)]);
    let held: Rc<RefCell<Option<EmbedPopups>>> = Rc::default();
    let keep = Rc::clone(&held);
    rig.shell.add_surface(
        bar_spec(),
        Box::new(move |attach: &Attach| {
            let popups = popups_of(attach, Some(fade()), &Stir::default());
            let mut content = EmbedContent::new(
                || Page.into_element(),
                (attach.output.width as f32, 32.0),
                attach.output.scale,
                Appearance::default(),
            );
            popups.bind(content.id(), attach);
            content
                .root_mut()
                .set_popup_backend(Rc::new(popups.clone()));
            *keep.borrow_mut() = Some(popups);
            Box::new(content)
        }),
    );
    rig.start();
    rig.turn();
    let bar = rig.node("bar DP-1");
    open_menu_on_bar(&mut rig, bar);
    let popups = held.borrow().clone().expect("the surface made its popups");
    assert_eq!(popups.open_count(), 1);

    popups.dismiss_all();
    for _ in 0..30 {
        rig.advance(FRAME);
    }
    assert_eq!(popups.open_count(), 0, "the backend forgot the menu");
    assert!(
        rig.shell.open_popups().is_empty(),
        "and the host took the card away"
    );
    // The opener heard of it: the page opens a menu again, and the card is the only one up.
    open_menu_on_bar(&mut rig, bar);
    assert_eq!(rig.warnings(), Vec::<String>::new());
}

#[test]
fn a_menu_the_toolkit_reveals_grows_about_the_point_it_names_over_the_time_it_names() {
    let mut rig = Rig::new(&[(DP1, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0)]);
    rig.shell.add_surface(
        bar_spec(),
        Box::new(|attach: &Attach| {
            let popups = popups_of(attach, Some(fade()), &Stir::default());
            let mut content = EmbedContent::new(
                || DeskPage.into_element(),
                (attach.output.width as f32, 32.0),
                attach.output.scale,
                Appearance::default(),
            );
            popups.bind(content.id(), attach);
            content
                .root_mut()
                .set_popup_backend(Rc::new(popups.clone()));
            Box::new(content)
        }),
    );
    rig.start();
    rig.turn();
    let bar = rig.node("bar DP-1");
    rig.comp.clear_sent();
    let card = open_menu_on_bar(&mut rig, bar);
    // The motion starts with the card's first picture, which a turn after it is up may not have written yet.
    for _ in 0..30 {
        rig.advance(FRAME);
    }
    // `DockPointMenu.qml`: from 0.9 about the card's top left corner, 80 ms.
    assert_eq!(
        (
            rig.comp.number(card.0, "pivot_x"),
            rig.comp.number(card.0, "pivot_y")
        ),
        (0.0, 0.0),
        "about the top left corner"
    );
    let ops = rig.comp.ops();
    let scale = |timed: bool| {
        ops.iter()
            .filter_map(|op| match op {
                TxOp::Set {
                    node,
                    key,
                    value: MirrorValue::List(v),
                    seconds,
                    ..
                } if node == &card.0 && key == "scale" && seconds.is_some() == timed => {
                    Some((v.clone(), *seconds))
                }
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let on_card: Vec<String> = ops
        .iter()
        .filter_map(|op| match op {
            TxOp::Set {
                node, key, seconds, ..
            } if node == &card.0 => Some(format!("{key} {seconds:?}")),
            _ => None,
        })
        .collect();
    assert_eq!(
        scale(false),
        [(
            vec![f64::from(0.9f32); 2]
                .into_iter()
                .chain([1.0])
                .collect::<Vec<_>>(),
            None
        )],
        "from 0.9; the card's writes: {on_card:?}"
    );
    assert_eq!(
        scale(true),
        [(vec![1.0, 1.0, 1.0], Some(0.08))],
        "to 1 over 80 ms"
    );
    assert_eq!(rig.warnings(), Vec::<String>::new());
}

#[test]
fn a_list_the_toolkit_does_not_reveal_fades_in_place() {
    let mut rig = Rig::new(&[(DP1, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0)]);
    rig.shell
        .add_surface(bar_spec(), page_bar(Some(fade()), &Stir::default()));
    rig.start();
    rig.turn();
    let bar = rig.node("bar DP-1");
    rig.comp.clear_sent();
    let card = open_menu_on_bar(&mut rig, bar);
    let scaled =
        rig.comp.ops().into_iter().any(
            |op| matches!(op, TxOp::Set { node, key, .. } if node == card.0 && key == "scale"),
        );
    assert!(!scaled, "no scale track");
}
