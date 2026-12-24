//! What the dock's icon effects cost a frame: the paint stage of a full dock strip, drawn again every frame, with and without them.
//!
//! It is a measurement, not a check, so it is ignored by default:
//! `cargo test --release --features testing --test dock_paint_cost -- --ignored --nocapture`.
//! The strip is the dock's surface at the sizes it has (12 tiles of a 56 px icon, three with a notification, one with an audio
//! badge, one with a failed launch, one Steam game), drawn into the buffer the host owns at scale 1 and 2.

use std::time::{Duration, Instant};

use bingux_ui::app_icon::app_icon;
use bingux_ui::desktop::{
    AppBody, Badges, Body, DockStrip, ICON_SHADOW, Indicators, Plate, Tile, dock_strip,
};
use bingux_ui::embed::{Appearance, EmbedRoot, take_frame_stages, time_frame_stages};
use bingux_ui::style::IconSize;
use freya::prelude::*;

const TILES: usize = 12;
const FRAMES: usize = 200;
const WARM_UP: usize = 30;

fn tile(index: usize, effects: bool) -> Tile {
    let badges = Badges {
        notifications: if index % 4 == 1 { (3, 1.0) } else { (0, 0.0) },
        audio: if index == 5 { 1.0 } else { 0.0 },
        steam: if index == 7 { 1.0 } else { 0.0 },
        ..Badges::default()
    };
    Tile {
        id: format!("tile-{index}"),
        x: index as f32 * 76.0,
        slot: 72.0,
        shift: 0.0,
        slide: 0.0,
        opacity: 1.0,
        scale: 1.0,
        plate: if index == 2 {
            Plate::Active
        } else {
            Plate::Clear
        },
        ring: 0.0,
        body: Body::App(AppBody {
            icon: "application-x-executable".to_owned(),
            show_icon: true,
            label: None,
            faded: index == 9,
            badges,
            effects,
        }),
        indicators: Indicators::default(),
        name: format!("tile {index}"),
        description: String::new(),
    }
}

fn strip(effects: bool) -> Element {
    dock_strip(DockStrip {
        icon: 56.0,
        item: 72.0,
        width: TILES as f32 * 76.0 + 16.0,
        height: 88.0,
        origin: 8.0,
        tiles: (0..TILES).map(|index| tile(index, effects)).collect(),
        divider: None,
        accent: None,
    })
    .into_element()
}

/// The mean paint and layout time of a frame, in milliseconds.
fn measure(effects: bool, scale: f64) -> (f64, f64) {
    let size = (TILES as f32 * 76.0 + 16.0, 88.0);
    let mut root = EmbedRoot::new(move || strip(effects), size, scale, Appearance::default());
    let mut pixels = vec![0_u8; root.pixel_buffer_len()];
    time_frame_stages();
    // Until the icons are in the cache, so no frame carries a rasterisation.
    let end = Instant::now() + Duration::from_secs(60);
    let mut whole = 0;
    while whole < 3 && Instant::now() < end {
        root.tick(Instant::now());
        root.render(&mut pixels);
        whole = if root.is_whole() { whole + 1 } else { 0 };
        std::thread::sleep(Duration::from_millis(16));
    }
    let (mut paint, mut layout) = (0.0, 0.0);
    for frame in 0..WARM_UP + FRAMES {
        root.invalidate();
        root.tick(Instant::now());
        root.render(&mut pixels);
        let stages = take_frame_stages();
        if frame >= WARM_UP {
            paint += stages.paint_ms.iter().sum::<f64>();
            layout += stages.layout_ms.iter().sum::<f64>();
        }
    }
    (paint / FRAMES as f64, layout / FRAMES as f64)
}

#[test]
#[ignore = "a measurement: run it by hand in a release build"]
fn the_icon_effects_cost_a_frame_of_the_dock_under_a_millisecond() {
    for scale in [1.0, 2.0] {
        let (plain, _) = measure(false, scale);
        let (effects, _) = measure(true, scale);
        println!(
            "scale {scale}: paint {plain:.3} ms without effects, {effects:.3} ms with, {:.3} ms more",
            effects - plain
        );
    }
}

/// Twelve icons in a row with one effect each time, to see which effect the cost is in.
fn icons_with(shadow: Option<SilhouetteShadow>, cut: bool, grey: bool) -> Element {
    let mut row = rect().horizontal().spacing(8.0).padding(8.0);
    for _ in 0..TILES {
        let mut icon = app_icon("application-x-executable", IconSize::App).edge(56.0);
        if let Some(shadow) = shadow {
            icon = icon.shadow(shadow);
        }
        if cut {
            icon = icon.cut_outs(vec![CutOut {
                x: 34.0,
                y: -6.0,
                width: 28.0,
                height: 28.0,
                radius: 14.0,
                strength: 1.0,
            }]);
        }
        if grey {
            icon = icon.desaturate(1.0);
        }
        row = row.child(icon);
    }
    row.into_element()
}

fn measure_icons(build: fn() -> Element, scale: f64) -> f64 {
    let size = (TILES as f32 * 64.0 + 16.0, 72.0);
    let mut root = EmbedRoot::new(build, size, scale, Appearance::default());
    let mut pixels = vec![0_u8; root.pixel_buffer_len()];
    time_frame_stages();
    let end = Instant::now() + Duration::from_secs(60);
    let mut whole = 0;
    while whole < 3 && Instant::now() < end {
        root.tick(Instant::now());
        root.render(&mut pixels);
        whole = if root.is_whole() { whole + 1 } else { 0 };
        std::thread::sleep(Duration::from_millis(16));
    }
    let mut paint = 0.0;
    for frame in 0..WARM_UP + FRAMES {
        root.invalidate();
        root.tick(Instant::now());
        root.render(&mut pixels);
        let stages = take_frame_stages();
        if frame >= WARM_UP {
            paint += stages.paint_ms.iter().sum::<f64>();
        }
    }
    paint / FRAMES as f64
}

fn none() -> Element {
    icons_with(None, false, false)
}
fn shadow_blur_only() -> Element {
    icons_with(
        Some(SilhouetteShadow {
            sharp: 0.0,
            ..ICON_SHADOW
        }),
        false,
        false,
    )
}
fn shadow_mixed() -> Element {
    icons_with(Some(ICON_SHADOW), false, false)
}
fn cut_only() -> Element {
    icons_with(None, true, false)
}
fn grey_only() -> Element {
    icons_with(None, false, true)
}

#[test]
#[ignore = "a measurement: run it by hand in a release build"]
fn which_effect_the_cost_is_in() {
    for scale in [1.0, 2.0] {
        for (name, build) in [
            ("none", none as fn() -> Element),
            ("shadow, one Gaussian", shadow_blur_only),
            ("shadow, mixed", shadow_mixed),
            ("cut-out only", cut_only),
            ("grey only", grey_only),
        ] {
            println!(
                "scale {scale}: {name}: paint {:.3} ms",
                measure_icons(build, scale)
            );
        }
    }
}
