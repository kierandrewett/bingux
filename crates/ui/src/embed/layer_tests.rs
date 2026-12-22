//! A node on a negative `Layer::Relative` in an embed root: what the lock screen's tint and the wallpaper under its scrim rely on.
//!
//! A node with `Layer::Relative(-n)` is painted before its siblings and before its parent's own fill, so a backdrop can sit in
//! nested boxes and still be drawn behind what follows it in the source. These tests draw one into an `EmbedRoot`, with and
//! without a clipping parent, and read the pixel back.

use std::time::{Duration, Instant};

use freya::prelude::*;

use super::*;
use crate::style::*;
use crate::surface::use_tokens;
use crate::theme::Tokens;

/// A backdrop on a negative layer that fills its parent.
#[derive(PartialEq)]
struct Backdrop {
    clipped: bool,
}

impl Component for Backdrop {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let behind = rect()
            .layer(Layer::Relative(-12))
            .width(Size::fill())
            .height(Size::fill())
            .tw(&tokens, &[bg(Paint::Accent)]);
        let parent = rect().width(Size::fill()).height(Size::fill());
        if self.clipped {
            parent.tw(&tokens, &[clip()]).child(behind)
        } else {
            parent.child(behind)
        }
    }
}

/// The pixel at `(x, y)` of the root's frame, as `[r, g, b]`, after the frames a root needs to settle.
fn pixel_after_frames(root: &mut EmbedRoot, x: u32, y: u32) -> [u8; 3] {
    let mut pixels = vec![0; root.pixel_buffer_len()];
    for _ in 0..20 {
        root.tick(Instant::now());
        root.render(&mut pixels);
        std::thread::sleep(Duration::from_millis(16));
    }
    let width = root.pixel_size().0;
    let at = ((y * width + x) * 4) as usize;
    [pixels[at], pixels[at + 1], pixels[at + 2]]
}

fn accent_of(appearance: &Appearance) -> [u8; 3] {
    let name = crate::theme::accent_named(&appearance.accent).expect("a named accent");
    let accent = Tokens::new(name, appearance.scheme, appearance.reduced_motion).accent;
    [accent.r(), accent.g(), accent.b()]
}

fn drawn(clipped: bool) -> ([u8; 3], [u8; 3]) {
    let appearance = Appearance::default();
    let mut root = EmbedRoot::new(
        move || Backdrop { clipped }.into_element(),
        (40.0, 40.0),
        1.0,
        appearance.clone(),
    );
    (pixel_after_frames(&mut root, 4, 4), accent_of(&appearance))
}

#[test]
fn a_node_on_a_negative_layer_is_drawn_in_an_embed_root() {
    let (found, wanted) = drawn(false);
    assert_eq!(found, wanted, "the backdrop's pixel");
}

#[test]
fn a_node_on_a_negative_layer_under_a_clipping_parent_is_drawn_in_an_embed_root() {
    let (found, wanted) = drawn(true);
    assert_eq!(found, wanted, "the backdrop's pixel under a clip");
}
