//! The host tells every content where its node is, so a content that follows a look has it written whatever it is: a bar, a
//! panel at a corner, an OSD in the overlay band, and a popup.
//!
//! None of the factories below calls `Content::attached` itself: the host does, on the one path every surface and popup takes.
//! A content that follows a look and is never told its node never has the look written, and nothing reports it, so each kind
//! is held to it here.
#![cfg(feature = "embed")]
mod support;

use std::time::Duration;

use bingux_shell_host::embed::EmbedContent;
use bingux_shell_host::{Anchor, Attach, Band, Edge, Look, PopupSpec, Rect, Size, SurfaceSpec};
use bingux_ui::embed::Appearance;
use bingux_ui::embed::view::{IntoElement, rect};
use support::Rig;

/// A content of `size` that follows a look of corner radius `radius`, and is not told its node by the factory that makes it.
fn following(size: (f32, f32), scale: f64, radius: f64) -> EmbedContent {
    let mut content =
        EmbedContent::new(|| rect().into_element(), size, scale, Appearance::default());
    content.follow_look(move |_, _| Look {
        radius,
        ..Look::default()
    });
    content
}

fn surface(rig: &mut Rig, name: &str, band: Band, anchor: Anchor, size: Size, radius: f64) {
    let mut spec = SurfaceSpec::new(name, band, anchor, size);
    if band == Band::Top && anchor == Anchor::TOP_BAR {
        spec.exclusive = Some(Edge::Top);
    }
    rig.shell.add_surface(
        spec,
        Box::new(move |attach: &Attach| {
            Box::new(following(
                (attach.tile.width as f32, attach.tile.height as f32),
                attach.output.scale,
                radius,
            ))
        }),
    );
}

#[test]
fn a_content_that_follows_a_look_has_it_written_for_every_kind_of_surface_and_for_a_popup() {
    let mut rig = Rig::new(&[(10, "DP-1", (0.0, 0.0, 800.0, 600.0), 1.0)]);
    surface(
        &mut rig,
        "bar",
        Band::Top,
        Anchor::TOP_BAR,
        Size {
            width: 0,
            height: 32,
        },
        3.0,
    );
    surface(
        &mut rig,
        "panel",
        Band::Top,
        Anchor::TOP_RIGHT,
        Size {
            width: 200,
            height: 300,
        },
        5.0,
    );
    surface(
        &mut rig,
        "osd",
        Band::Overlay,
        Anchor::BOTTOM_BAR,
        Size {
            width: 0,
            height: 80,
        },
        7.0,
    );
    let popup = rig.shell.handle().open_popup(
        PopupSpec::new("menu", Rect::new(40.0, 30.0, 50.0, 20.0), (100.0, 100.0)),
        Box::new(following((100.0, 100.0), 1.0, 9.0)),
    );
    rig.start();
    rig.turn();
    rig.advance(Duration::from_millis(50));
    for (name, radius) in [("bar DP-1", 3.0), ("panel DP-1", 5.0), ("osd DP-1", 7.0)] {
        let node = rig.node(name);
        assert_eq!(
            rig.comp.number(node.0, "corner_radius"),
            radius,
            "the look {name} follows is written to its node"
        );
    }
    let node = rig.shell.popup_node(popup).expect("the popup's node");
    assert_eq!(
        rig.comp.number(node.0, "corner_radius"),
        9.0,
        "and a popup's"
    );
    assert_eq!(rig.warnings(), Vec::<String>::new());
}
