//! The colour of an application's icon (`IconAccent.qml`, with the sampling of `render-os-icons.py`).
//!
//! The dock draws the audio badge of a tile, the pin preview and the play button and seek bar of a player's card in a colour
//! taken from the application's icon: the icon is drawn at 32 px, its pixels are sorted into buckets of 32 levels a channel,
//! the eight fullest buckets are the palette, and the palette's most saturated, mid-light colour is the accent, lifted until it
//! reads on the raised card. [`icon_accent`] answers that colour and the ink to put on it; an icon that cannot be read gives
//! the desktop's own accent, lifted the same way.

use std::collections::{HashMap, HashSet};
use std::sync::{LazyLock, Mutex};

use freya::engine::prelude::{
    AlphaType, ColorType, FilterMode, FontMgr, ImageInfo, MipmapMode, SamplingOptions, SkData,
    SkImage, raster_n32_premul, svg,
};
use freya::prelude::*;

use crate::app_icon::resolve;
use crate::contrast::ratio_opaque;
use crate::surface::ink_on;

/// The side the icon is sampled at.
const SAMPLE: i32 = 32;
/// How many colours the palette keeps.
const PALETTE: usize = 8;
/// Levels a channel falls in before pixels are counted together.
const LEVEL: u8 = 32;
/// The least contrast the accent keeps against the card, and how far one lift of its lightness goes (`IconAccent.qml`).
const LEAST_CONTRAST: f32 = 3.0;
const LIFT: f32 = 0.025;
const LIFT_STEPS: usize = 20;
const LIGHTEST: f32 = 0.95;

/// An application's accent and the ink that reads on it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct IconAccent {
    pub color: Color,
    pub foreground: Color,
}

type Palette = Vec<[u8; 3]>;

/// What the worker has read, by icon name, and the names it is reading. A palette is made off the thread that draws: finding an
/// icon's file and decoding it are file reads.
#[derive(Default)]
struct Palettes {
    done: HashMap<String, Palette>,
    pending: HashSet<String>,
}

static PALETTES: LazyLock<Mutex<Palettes>> = LazyLock::new(Default::default);

/// The accent of the icon `name` as it reads on `card`, the colour the card is drawn in. `fallback` is the colour for an icon that
/// has no colour to give (the desktop's accent), and for one whose palette is not read yet: this never reads a file, so call
/// [`prefetch_icon_accent`] when the icon is first known and the next draw has the palette.
pub fn icon_accent(name: &str, card: Color, fallback: Color) -> IconAccent {
    let palette = PALETTES
        .lock()
        .ok()
        .and_then(|all| all.done.get(name).cloned())
        .unwrap_or_default();
    let color = pick(&palette, card, fallback);
    IconAccent {
        color,
        foreground: ink_on(color),
    }
}

/// Whether the palette of the icon `name` has been read: [`icon_accent`] then answers the icon's colour and not the fallback. A host
/// asks this of an icon it prefetched, to know the next draw has the colour.
pub fn icon_accent_read(name: &str) -> bool {
    PALETTES.lock().is_ok_and(|all| all.done.contains_key(name))
}

/// Starts reading the palette of the icon `name` on a worker, once. The draw that comes after it is done has the icon's colour;
/// the one before it has the fallback.
pub fn prefetch_icon_accent(name: &str) {
    if name.is_empty() {
        return;
    }
    let Ok(mut all) = PALETTES.lock() else {
        return;
    };
    if all.done.contains_key(name) || !all.pending.insert(name.to_owned()) {
        return;
    }
    drop(all);
    let name = name.to_owned();
    crate::task::spawn_detached("icon-accent", move || {
        let palette = sample(&name).unwrap_or_default();
        if let Ok(mut all) = PALETTES.lock() {
            all.pending.remove(&name);
            all.done.insert(name, palette);
        }
    });
}

/// The icon drawn at 32 px, as straight RGBA pixels.
fn render(name: &str) -> Option<Vec<u8>> {
    let file = resolve(name, SAMPLE as u32)?;
    let mut surface = raster_n32_premul((SAMPLE, SAMPLE))?;
    let canvas = surface.canvas();
    if let Some(text) = file.svg {
        let text = fit(std::str::from_utf8(&text).ok()?, SAMPLE);
        let dom = svg::Dom::from_str(text, FontMgr::default()).ok()?;
        dom.render(canvas);
    } else {
        let bytes = crate::runtime::read_file(&file.path).ok()?;
        let image = SkImage::from_encoded(SkData::new_copy(&bytes))?;
        let scale =
            (SAMPLE as f32 / image.width() as f32).min(SAMPLE as f32 / image.height() as f32);
        let (width, height) = (image.width() as f32 * scale, image.height() as f32 * scale);
        canvas.translate((
            (SAMPLE as f32 - width) / 2.0,
            (SAMPLE as f32 - height) / 2.0,
        ));
        canvas.scale((scale, scale));
        canvas.draw_image_with_sampling_options(
            &image,
            (0.0, 0.0),
            SamplingOptions::new(FilterMode::Linear, MipmapMode::Linear),
            None,
        );
    }
    let info = ImageInfo::new(
        (SAMPLE, SAMPLE),
        ColorType::RGBA8888,
        AlphaType::Unpremul,
        None,
    );
    let row = info.min_row_bytes();
    let mut bytes = vec![0u8; info.compute_byte_size(row)];
    surface
        .canvas()
        .read_pixels(&info, &mut bytes, row, (0, 0))
        .then_some(bytes)
}

/// `svg` with its root drawn `side` px square: the root's own `width` and `height` are replaced, so its `viewBox` fits in.
fn fit(svg: &str, side: i32) -> String {
    let Some(start) = svg.find("<svg") else {
        return svg.to_owned();
    };
    let Some(length) = svg[start..].find('>') else {
        return svg.to_owned();
    };
    let end = start + length;
    let inner = &svg[start + "<svg".len()..end];
    let (inner, closing) = match inner.strip_suffix('/') {
        Some(inner) => (inner, "/"),
        None => (inner, ""),
    };
    let mut kept = String::new();
    let mut rest = inner;
    loop {
        rest = rest.trim_start();
        if rest.is_empty() {
            break;
        }
        let name_end = rest
            .find(|c: char| c == '=' || c.is_whitespace())
            .unwrap_or(rest.len());
        let name = &rest[..name_end];
        let after = rest[name_end..].trim_start();
        let (value_end, tail) = match after.strip_prefix('=') {
            Some(value) => {
                let value = value.trim_start();
                let used = match value.chars().next() {
                    Some(quote @ ('"' | '\'')) => value[1..]
                        .find(quote)
                        .map_or(value.len(), |close| close + 2),
                    _ => value.find(char::is_whitespace).unwrap_or(value.len()),
                };
                (used, &value[used..])
            }
            None => (0, after),
        };
        if name != "width" && name != "height" {
            kept.push(' ');
            kept.push_str(name);
            if value_end > 0 {
                let value = after.strip_prefix('=').unwrap_or(after).trim_start();
                kept.push('=');
                kept.push_str(&value[..value_end]);
            }
        }
        rest = tail;
    }
    format!(
        "{}<svg{kept} width=\"{side}\" height=\"{side}\"{closing}{}",
        &svg[..start],
        &svg[end..]
    )
}

/// The eight fullest buckets' average colours, fullest first (`sample_palette`).
fn sample(name: &str) -> Option<Palette> {
    let pixels = render(name)?;
    // Buckets of equal count stay in the order they were first met.
    let mut order: Vec<[u8; 3]> = Vec::new();
    let mut buckets: HashMap<[u8; 3], [u32; 4]> = HashMap::new();
    for pixel in pixels.chunks_exact(4) {
        if pixel[3] < 128 {
            continue;
        }
        let key = [pixel[0] / LEVEL, pixel[1] / LEVEL, pixel[2] / LEVEL];
        let bucket = buckets.entry(key).or_insert_with(|| {
            order.push(key);
            [0; 4]
        });
        for channel in 0..3 {
            bucket[channel] += u32::from(pixel[channel]);
        }
        bucket[3] += 1;
    }
    let mut keys = order;
    keys.sort_by_key(|key| std::cmp::Reverse(buckets[key][3]));
    Some(
        keys.into_iter()
            .take(PALETTE)
            .map(|key| {
                let bucket = buckets[&key];
                [0, 1, 2].map(|channel| (bucket[channel] as f32 / bucket[3] as f32).round() as u8)
            })
            .collect(),
    )
}

/// The colour of a palette that reads on `card` (`IconAccent.pickColor`).
fn pick(palette: &Palette, card: Color, fallback: Color) -> Color {
    let mut selected = [fallback.r(), fallback.g(), fallback.b()];
    let mut score = 0.0_f32;
    for rgb in palette {
        let (_, hsv_saturation, _) = hsv(*rgb);
        let (_, _, lightness) = hsl(*rgb);
        if hsv_saturation < 0.08 {
            continue;
        }
        let weight = hsv_saturation * (1.0 - (lightness - 0.5).abs());
        if weight > score {
            selected = *rgb;
            score = weight;
        }
    }
    // ui-lint: allow(a colour read out of an icon's pixels is a value of the picture, not a token)
    let colour = |rgb: [u8; 3]| Color::from_rgb(rgb[0], rgb[1], rgb[2]);
    let (hue, saturation, mut lightness) = hsl(selected);
    let mut lifted = selected;
    for _ in 0..LIFT_STEPS {
        if ratio_opaque(colour(lifted), card) >= LEAST_CONTRAST {
            break;
        }
        lightness = (lightness + LIFT).min(LIGHTEST);
        lifted = from_hsl(hue, saturation, lightness);
    }
    colour(lifted)
}

fn hsv(rgb: [u8; 3]) -> (f32, f32, f32) {
    let [r, g, b] = rgb.map(|c| f32::from(c) / 255.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let delta = max - min;
    let saturation = if max == 0.0 { 0.0 } else { delta / max };
    (hue(r, g, b, max, delta), saturation, max)
}

fn hsl(rgb: [u8; 3]) -> (f32, f32, f32) {
    let [r, g, b] = rgb.map(|c| f32::from(c) / 255.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let delta = max - min;
    let lightness = (max + min) / 2.0;
    let saturation = if delta == 0.0 {
        0.0
    } else {
        delta / (1.0 - (2.0 * lightness - 1.0).abs())
    };
    (hue(r, g, b, max, delta), saturation, lightness)
}

/// The hue as a fraction of the circle.
fn hue(r: f32, g: f32, b: f32, max: f32, delta: f32) -> f32 {
    if delta == 0.0 {
        return 0.0;
    }
    let sector = if max == r {
        ((g - b) / delta).rem_euclid(6.0)
    } else if max == g {
        (b - r) / delta + 2.0
    } else {
        (r - g) / delta + 4.0
    };
    sector / 6.0
}

fn from_hsl(hue: f32, saturation: f32, lightness: f32) -> [u8; 3] {
    let chroma = (1.0 - (2.0 * lightness - 1.0).abs()) * saturation;
    let sector = hue * 6.0;
    let x = chroma * (1.0 - (sector.rem_euclid(2.0) - 1.0).abs());
    let (r, g, b) = match sector as u32 {
        0 => (chroma, x, 0.0),
        1 => (x, chroma, 0.0),
        2 => (0.0, chroma, x),
        3 => (0.0, x, chroma),
        4 => (x, 0.0, chroma),
        _ => (chroma, 0.0, x),
    };
    let m = lightness - chroma / 2.0;
    [r, g, b].map(|c| ((c + m) * 255.0).round().clamp(0.0, 255.0) as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card() -> Color {
        // ui-lint: allow(test fixture colour)
        Color::from_rgb(0x30, 0x30, 0x34)
    }

    fn fallback() -> Color {
        // ui-lint: allow(test fixture colour)
        Color::from_rgb(0x35, 0x84, 0xe4)
    }

    #[test]
    fn the_most_saturated_mid_light_colour_of_the_palette_is_the_accent() {
        let palette = vec![[0x80, 0x80, 0x80], [0xe0, 0x30, 0x30], [0xe0, 0xd0, 0xd0]];
        let accent = pick(&palette, card(), fallback());
        assert!(
            accent.r() >= 0xe0 && accent.g() < 0x80 && accent.b() < 0x80,
            "{accent:?}"
        );
    }

    #[test]
    fn a_palette_of_greys_gives_the_desktops_accent() {
        let palette = vec![[0x80, 0x80, 0x80], [0xf0, 0xf0, 0xf0]];
        assert_eq!(pick(&palette, card(), fallback()), fallback());
    }

    #[test]
    fn a_dark_colour_is_lifted_until_it_reads_on_the_card() {
        let accent = pick(&vec![[0x10, 0x10, 0x60]], card(), fallback());
        assert!(
            ratio_opaque(accent, card()) >= LEAST_CONTRAST - 0.1,
            "{accent:?}"
        );
        assert!(
            accent.b() > 0x60,
            "the hue is kept and the lightness raised"
        );
    }

    #[test]
    fn the_root_of_a_vector_icon_is_drawn_square() {
        let text = r#"<?xml version="1.0"?><svg xmlns="http://www.w3.org/2000/svg" width="48px" height="24" viewBox="0 0 48 24"><rect width="10" height="10"/></svg>"#;
        let fitted = fit(text, 32);
        assert!(
            fitted.contains(r#"width="32" height="32""#)
                && fitted.contains("viewBox=\"0 0 48 24\""),
            "{fitted}"
        );
        assert!(!fitted.contains("48px"), "{fitted}");
        assert!(
            fitted.contains(r#"<rect width="10" height="10"/>"#),
            "the shapes keep their own sizes: {fitted}"
        );
    }

    #[test]
    fn hue_saturation_and_lightness_round_trip() {
        for rgb in [[0xe0, 0x30, 0x30], [0x20, 0xa0, 0x60], [0x30, 0x40, 0xd0]] {
            let (h, s, l) = hsl(rgb);
            let back = from_hsl(h, s, l);
            for channel in 0..3 {
                assert!(
                    back[channel].abs_diff(rgb[channel]) <= 1,
                    "{rgb:?} {back:?}"
                );
            }
        }
    }
}
