//! Contract tests of the embed popups: where a popup that a bingux-ui root asks for goes on the output.
//!
//! Run with `--features embed`.
#![cfg(feature = "embed")]
mod support;

use std::time::Duration;

use bingux_shell_host::embed::{EmbedContent, EmbedPopups};
use bingux_shell_host::{Anchor, Attach, Band, Look, Nid, Size, SurfaceSpec};
use bingux_ui::embed::Appearance;
use bingux_ui::embed::view::{
    Component, ContainerSizeExt, Event, EventHandlersExt, IntoElement, PointerEventData, rect,
};
use bingux_ui::prelude::{menu_item, use_overlays};
use gnoblin_tree_client::tree_mirror::MirrorValue;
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
    for _ in 0..6 {
        rig.advance(Duration::from_millis(50));
    }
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
