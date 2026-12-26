//! What the dock's icon effects cost a frame: the paint stage of a full dock strip, drawn again every frame, with no effects, with
//! the effects drawn live and with the effects baked into the icons' pictures.
//!
//! It is a measurement, not a check, so it is ignored by default:
//! `cargo test --release --features testing --test dock_paint_cost -- --ignored --nocapture --test-threads=1`.
//! The strip is the dock's surface at the sizes it has (12 tiles of a 56 px icon from a file, three with a notification, one with an
//! audio badge, one with a failed launch, one Steam game), drawn into the buffer the host owns at scale 1 and 2. Each figure is the
//! median of five runs, each the mean of 200 frames.

use std::sync::LazyLock;
use std::time::{Duration, Instant};

use bingux_ui::app_icon::app_icon;
use bingux_ui::desktop::{
    AppBody, Badges, Body, DockStrip, ICON_SHADOW, Indicators, Plate, Tile, dock_strip,
};
use bingux_ui::embed::{Appearance, EmbedRoot, take_frame_stages, time_frame_stages};
use bingux_ui::style::IconSize;
use freya::prelude::*;
use freya_components::baked::{bakes_landed, set_live_only};

const TILES: usize = 12;
const FRAMES: usize = 200;
const WARM_UP: usize = 30;
const RUNS: usize = 5;

/// An icon of the shape most icons have: a rounded square with a clear margin round it, and a mark in it.
const FILE_ICON: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="56" height="56" viewBox="0 0 56 56"><defs><linearGradient id="g" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#4f8cf7"/><stop offset="1" stop-color="#2556c7"/></linearGradient></defs><rect x="4" y="4" width="48" height="48" rx="11" fill="url(#g)"/><circle cx="28" cy="28" r="10" fill="#ffffff"/></svg>"##;

/// The icon as a file: an icon named by its path is read from it, so the measurement does not depend on the machine's icon themes.
static ICON: LazyLock<String> = LazyLock::new(|| {
    let dir = std::env::temp_dir().join(format!("bingux-ui-paint-cost-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a directory for the icon");
    let path = dir.join("icon.svg");
    std::fs::write(&path, FILE_ICON).expect("the icon is written");
    path.to_string_lossy().into_owned()
});

/// How the effects of the icons are drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Effects {
    /// The icons have none.
    None,
    /// In a layer of their own, with the blur, in every frame.
    Live,
    /// Into the icon's picture once, on a worker.
    Baked,
}

/// Draws the effects live on this thread's windows until dropped.
struct LiveOnly;

impl LiveOnly {
    fn on() -> Self {
        set_live_only(true);
        Self
    }
}

impl Drop for LiveOnly {
    fn drop(&mut self) {
        set_live_only(false);
    }
}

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
            icon: ICON.clone(),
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

/// Draws `build` into a root of `size` until it is whole, then again in every frame, and returns the mean paint time of a frame in
/// milliseconds.
fn paint_ms(build: impl Fn() -> Element + 'static, size: (f32, f32), scale: f64) -> f64 {
    let mut root = EmbedRoot::new(build, size, scale, Appearance::default());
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

/// The paint time of `build` in `effects`, five runs: each is a new root, and a baked one has to make its pictures again.
fn runs(
    build: impl Fn() -> Element + Clone + 'static,
    size: (f32, f32),
    scale: f64,
    effects: Effects,
) -> Vec<f64> {
    (0..RUNS)
        .map(|_| {
            let landed = bakes_landed();
            let _live = (effects == Effects::Live).then(LiveOnly::on);
            let ms = paint_ms(build.clone(), size, scale);
            match effects {
                Effects::Baked => assert!(
                    bakes_landed() > landed,
                    "the effects were baked into the icons' pictures"
                ),
                _ => assert_eq!(bakes_landed(), landed, "nothing was baked"),
            }
            ms
        })
        .collect()
}

fn median(runs: &[f64]) -> f64 {
    let mut sorted = runs.to_vec();
    sorted.sort_by(f64::total_cmp);
    sorted[sorted.len() / 2]
}

#[test]
#[ignore = "a measurement: run it by hand in a release build"]
fn the_icon_effects_cost_a_frame_of_the_dock() {
    let size = (TILES as f32 * 76.0 + 16.0, 88.0);
    for scale in [1.0, 2.0] {
        let none = runs(|| strip(false), size, scale, Effects::None);
        let live = runs(|| strip(true), size, scale, Effects::Live);
        let baked = runs(|| strip(true), size, scale, Effects::Baked);
        for (name, ms) in [("no effects", &none), ("live", &live), ("baked", &baked)] {
            println!(
                "scale {scale}: {name}: paint median {:.3} ms of {:.3?}",
                median(ms),
                ms
            );
        }
        println!(
            "scale {scale}: the effects add {:.3} ms a frame drawn live and {:.3} ms baked",
            median(&live) - median(&none),
            median(&baked) - median(&none)
        );
    }
}

/// Which of the icon effects a row of twelve icons has.
#[derive(Clone, Copy)]
struct Case {
    name: &'static str,
    shadow: Option<SilhouetteShadow>,
    cut: bool,
    grey: bool,
}

impl Case {
    fn any(&self) -> bool {
        self.shadow.is_some() || self.cut || self.grey
    }

    /// Twelve icons in a row.
    fn row(&self) -> Element {
        let mut row = rect().horizontal().spacing(8.0).padding(8.0);
        for _ in 0..TILES {
            let mut icon = app_icon(ICON.as_str(), IconSize::App).edge(56.0);
            if let Some(shadow) = self.shadow {
                icon = icon.silhouette_shadow(shadow);
            }
            if self.cut {
                icon = icon.cut_outs(vec![CutOut {
                    x: 34.0,
                    y: -6.0,
                    width: 28.0,
                    height: 28.0,
                    radius: 14.0,
                    strength: 1.0,
                }]);
            }
            if self.grey {
                icon = icon.desaturate(1.0);
            }
            row = row.child(icon);
        }
        row.into_element()
    }
}

#[test]
#[ignore = "a measurement: run it by hand in a release build"]
fn which_effect_the_cost_is_in() {
    let size = (TILES as f32 * 64.0 + 16.0, 72.0);
    let none = Case {
        name: "none",
        shadow: None,
        cut: false,
        grey: false,
    };
    let cases = [
        none,
        Case {
            name: "shadow, one Gaussian",
            shadow: Some(SilhouetteShadow {
                sharp: 0.0,
                ..ICON_SHADOW
            }),
            ..none
        },
        Case {
            name: "shadow, mixed",
            shadow: Some(ICON_SHADOW),
            ..none
        },
        Case {
            name: "cut-out only",
            cut: true,
            ..none
        },
        Case {
            name: "grey only",
            grey: true,
            ..none
        },
        Case {
            name: "all three",
            shadow: Some(ICON_SHADOW),
            cut: true,
            grey: true,
        },
    ];
    for scale in [1.0, 2.0] {
        for case in cases {
            let live = median(&runs(move || case.row(), size, scale, Effects::Live));
            let baked_as = if case.any() {
                Effects::Baked
            } else {
                Effects::None
            };
            let baked = median(&runs(move || case.row(), size, scale, baked_as));
            println!(
                "scale {scale}: {}: paint {live:.3} ms live, {baked:.3} ms baked",
                case.name
            );
        }
    }
}
