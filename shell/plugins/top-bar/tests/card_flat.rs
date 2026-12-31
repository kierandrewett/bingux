//! A card of the bar on a renderer that cannot blur is opaque: the flat palette replaces the glass, as it does for the bar itself.
//! A card whose tree kept the glass palette there showed the picture behind it, sharp, through its translucent fill.
//!
//! The card is drawn by an embed root on a clear ground, so the alpha of a pixel in the fill alone (clear of the heading and of the
//! card's edge) is the alpha of the fill.

mod common;
use common::Calendar;

/// The alpha of the card's fill: a pixel on the centre line, 4 px under the card's top edge, which holds no text.
fn fill_alpha(calendar: &Calendar) -> u8 {
    let (width, _) = calendar.size();
    calendar.pixels[(4 * width + width / 2) * 4 + 3]
}

#[test]
fn a_card_is_opaque_when_the_renderer_cannot_blur() {
    let alpha = fill_alpha(&Calendar::scoped(true));
    assert_eq!(
        alpha, 255,
        "the flat card shows what is behind it: its fill has alpha {alpha}"
    );
}

#[test]
fn a_card_is_translucent_when_the_renderer_blurs() {
    let alpha = fill_alpha(&Calendar::scoped(false));
    assert!(
        (1..255).contains(&alpha),
        "the glass card's fill is translucent over the blur: alpha {alpha}"
    );
}
