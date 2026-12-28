//! A label of emoji draws coloured glyphs, whichever way the system's `Noto Color Emoji` is built.
//!
//! The package of the font ships two builds: Debian's `fonts-noto-color-emoji` is the bitmap one (`CBDT`), Fedora's
//! `google-noto-color-emoji-fonts` the vector one (`COLRv1`). The test draws through the same font collection the shell uses and
//! looks for saturated pixels: a missing glyph draws nothing or a grey outline, a colour glyph draws yellow, green and red.
//! It runs against whichever font fontconfig finds under that name; `FONTCONFIG_FILE` picks the other build.

use std::time::{Duration, Instant};

use bingux_ui::embed::{Appearance, EmbedRoot};
use freya::prelude::*;

const SIZE: (f32, f32) = (360.0, 80.0);

#[derive(PartialEq, Clone)]
struct Emoji(Option<&'static str>);

impl Component for Emoji {
    fn render(&self) -> impl IntoElement {
        let text = label().text("😀🍋🌿👋").font_size(28.0).max_lines(1);
        let text = match self.0 {
            Some(family) => text.font_family(family),
            None => text,
        };
        rect()
            .expanded()
            .background((255, 255, 255))
            .padding(8.0)
            .child(text)
    }
}

/// How many pixels of the frame are saturated: the channels of a colour glyph's pixel differ by far more than anti-aliasing of
/// grey text makes them differ.
fn saturated(family: Option<&'static str>) -> usize {
    let mut root = EmbedRoot::new(
        move || Emoji(family).into_element(),
        SIZE,
        1.0,
        Appearance::default(),
    );
    root.set_clear_color([255, 255, 255, 255]);
    let mut pixels = vec![0u8; root.pixel_buffer_len()];
    let mut quiet = 0;
    for _ in 0..80 {
        root.tick(Instant::now());
        if root.render(&mut pixels).is_empty() {
            quiet += 1;
            if quiet == 4 {
                break;
            }
        } else {
            quiet = 0;
        }
        std::thread::sleep(Duration::from_millis(16));
    }
    if let Ok(path) = std::env::var("BINGUX_EMOJI_DUMP") {
        let (w, h) = root.pixel_size();
        let mut ppm = format!("P6 {w} {h} 255\n").into_bytes();
        for px in pixels.chunks_exact(4) {
            ppm.extend_from_slice(&px[..3]);
        }
        let name = family.unwrap_or("default").replace(' ', "-");
        std::fs::write(format!("{path}-{name}.ppm"), ppm).expect("the dump is written");
    }
    pixels
        .chunks_exact(4)
        .filter(|px| {
            let (hi, lo) = (px[..3].iter().max().unwrap(), px[..3].iter().min().unwrap());
            hi - lo > 80
        })
        .count()
}

#[test]
fn emoji_named_by_family_draw_in_colour() {
    let drawn = saturated(Some("Noto Color Emoji"));
    assert!(
        drawn > 400,
        "only {drawn} saturated pixels: the glyphs are missing"
    );
}

#[test]
fn emoji_with_no_family_draw_in_colour_by_fallback() {
    let drawn = saturated(None);
    assert!(
        drawn > 400,
        "only {drawn} saturated pixels: the glyphs are missing"
    );
}
