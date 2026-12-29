//! A bingux-ui root that outlives its popups: the popup it is shown in the second time has its whole picture.
//!
//! The window switcher keeps one root for every strip it shows, so that the next strip finds a tree that is laid out and text that is
//! shaped. A strip is a popup with a buffer of its own, and the buffer is empty when the popup is new. The host owes the
//! compositor the whole of it, and the root has to say its whole frame changed even though it is the same size as the last one.
//!
//! Run with `--features embed`.
#![cfg(feature = "embed")]
mod support;

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use bingux_shell_host::embed::EmbedContent;
use bingux_shell_host::{
    Attach, Caps, Content, Damage, Frame, Input, Nid, PopupId, PopupSpec, Rect, Waker,
};
use bingux_ui::embed::Appearance;
use bingux_ui::embed::view::*;
use support::Rig;

const DP1: u64 = 10;
const UP: Duration = Duration::from_secs(10);

/// A root that draws one colour over its whole buffer.
fn solid() -> EmbedContent {
    EmbedContent::new(
        || {
            rect()
                .expanded()
                .background(Color::from_rgb(200, 40, 40))
                .into_element()
        },
        (160.0, 80.0),
        1.0,
        Appearance::default(),
    )
}

/// What the popups of the test show: the root they share, the way the switcher's strips do.
struct Lent(Rc<RefCell<EmbedContent>>);

impl Content for Lent {
    fn resize(&mut self, width: f64, height: f64, scale: f64, caps: &Caps) {
        self.0.borrow_mut().resize(width, height, scale, caps);
    }

    fn input(&mut self, input: &Input) {
        self.0.borrow_mut().input(input);
    }

    fn tick(&mut self, now: Instant) {
        self.0.borrow_mut().tick(now);
    }

    fn next_frame_due(&self) -> Option<Instant> {
        self.0.borrow().next_frame_due()
    }

    fn render(&mut self, frame: &mut Frame) -> Damage {
        self.0.borrow_mut().render(frame)
    }

    fn attached(&mut self, attach: &Attach) {
        self.0.borrow_mut().attached(attach);
    }

    fn set_waker(&mut self, waker: Waker) {
        self.0.borrow_mut().set_waker(waker);
    }
}

fn spec() -> PopupSpec {
    let mut spec = PopupSpec::new("strip", Rect::new(100.0, 100.0, 160.0, 80.0), (160.0, 80.0));
    spec.rect = Some(Rect::new(100.0, 100.0, 160.0, 80.0));
    spec
}

/// The alpha of the middle pixel of the last picture written to `node` that carries pixels (a write of the header alone keeps the
/// buffer as it is): 0 for a buffer nobody drew in.
fn middle_alpha(rig: &Rig, node: Nid) -> u8 {
    let last = rig.comp.ops().into_iter().rev().find_map(|op| match op {
        gnoblin_tree_client::tree_mirror::TxOp::Set {
            node: n,
            key,
            value: gnoblin_tree_client::tree_mirror::MirrorValue::Bytes(bytes),
            ..
        } if n == node.0 && key == "pixels" && bytes.len() > 16 => Some(bytes),
        _ => None,
    });
    let Some(bytes) = last else {
        return 0;
    };
    let word = |at: usize| {
        u32::from_le_bytes(bytes[at * 4..at * 4 + 4].try_into().expect("four bytes")) as usize
    };
    let (width, height, rects) = (word(1), word(2), word(3));
    let start = (4 + rects * 4) * 4;
    bytes[start + ((height / 2) * width + width / 2) * 4 + 3]
}

fn drawn(rig: &Rig, id: PopupId) -> bool {
    rig.shell
        .popup_node(id)
        .is_some_and(|node| middle_alpha(rig, node) > 200)
}

#[test]
fn a_popup_shown_again_over_a_root_of_the_same_size_is_drawn_whole() {
    let mut rig = Rig::new(&[(DP1, "DP-1", (0.0, 0.0, 1280.0, 720.0), 1.0)]);
    rig.start();
    let root = Rc::new(RefCell::new(solid()));
    let handle = rig.shell.handle();

    let first = handle.open_popup(spec(), Box::new(Lent(Rc::clone(&root))));
    assert!(
        rig.until(UP, |rig| drawn(rig, first)),
        "the first popup is drawn"
    );
    handle.close_popup(first);
    assert!(
        rig.until(UP, |rig| rig.shell.popup_node(first).is_none()),
        "the first popup is gone"
    );

    let second = handle.open_popup(spec(), Box::new(Lent(Rc::clone(&root))));
    assert!(
        rig.until(UP, |rig| rig.shell.popup_node(second).is_some()),
        "the second popup opened"
    );
    assert!(
        rig.until(UP, |rig| drawn(rig, second)),
        "the second popup's buffer has the root's picture, not the empty buffer it was made with"
    );
    assert_eq!(rig.warnings(), Vec::<String>::new());
}
