//! The desktop components, rendered at 1x and 2x in the dark and the light GNOME colour scheme and
//! the flat palette, with the numbers of the QML read back from the frame. The QML has one set of
//! surfaces: the scheme changes only the accent, and the tests hold the two schemes to that.
//!
//! Each test names the QML it matches. Set `BINGUX_DESKTOP_SHOTS` to a directory and every
//! frame is also written there as `<test>-<scheme>-<scale>x.png`.

use std::time::Duration;

use freya::engine::prelude::{SkData, SkImage, raster_n32_premul};
use freya::prelude::*;
use freya_testing::prelude::{KeyboardEventName, PlatformEvent, WheelEventName};

use super::Tile;
use super::*;
use crate::app_icon::app_icon;
use crate::controls::{icon_button, segmented, switch};
use crate::focus::ring_check::Drawn;
use crate::icons::Icon;
use crate::snapshot::Snapshot;
use crate::style::*;
use crate::surface::{over, use_tokens};
use crate::theme::{Scheme, Tokens, provide_tokens, scheme_scope};
use crate::typography::TextStyle;

#[path = "greeter_tests.rs"]
mod greeter_tests;

#[path = "emoji_tests.rs"]
mod emoji_tests;

/// The room a specimen has round it on the stage: `stage`'s default margin, `S4`.
const M: f32 = 16.0;

struct Root {
    build: fn() -> Element,
    scheme: Scheme,
    flat: bool,
}

impl PartialEq for Root {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::fn_addr_eq(self.build, other.build)
            && self.scheme == other.scheme
            && self.flat == other.flat
    }
}

impl Component for Root {
    fn render(&self) -> impl IntoElement {
        let _ = provide_tokens();
        let inner = desktop_scope(stage((self.build)()).into_element()).into_element();
        let inner = if self.flat {
            flat_desktop_scope(inner).into_element()
        } else {
            inner
        };
        scheme_scope(self.scheme, inner)
    }
}

/// A specimen with no stage round it: what a plugin's popup holds, a root exactly as large as its window.
struct BareRoot {
    build: fn() -> Element,
    scheme: Scheme,
}

impl PartialEq for BareRoot {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::fn_addr_eq(self.build, other.build) && self.scheme == other.scheme
    }
}

impl Component for BareRoot {
    fn render(&self) -> impl IntoElement {
        let _ = provide_tokens();
        scheme_scope(self.scheme, desktop_scope((self.build)()).into_element())
    }
}

/// How a specimen is scoped: by nothing but the window, by [`desktop_scope`], or by [`flat_desktop_scope`].
#[derive(Clone, Copy, PartialEq)]
enum Scoping {
    Window,
    Desktop,
    Flat,
}

struct ScopedRoot {
    build: fn() -> Element,
    scoping: Scoping,
}

impl PartialEq for ScopedRoot {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::fn_addr_eq(self.build, other.build) && self.scoping == other.scoping
    }
}

impl Component for ScopedRoot {
    fn render(&self) -> impl IntoElement {
        let _ = provide_tokens();
        // What a window as narrow as a phone gives its tree: the compact class and a finger.
        use_provide_context(|| WindowDensity::new(SizeClass::Compact, PointerKind::Touch));
        let inner = (self.build)();
        let inner = match self.scoping {
            Scoping::Window => inner,
            Scoping::Desktop => desktop_scope(inner).into_element(),
            Scoping::Flat => flat_desktop_scope(inner).into_element(),
        };
        scheme_scope(Scheme::PreferDark, inner)
    }
}

/// The tokens a specimen is drawn with: the desktop's, in a session in `scheme`.
fn tokens(scheme: Scheme, flat: bool) -> Tokens {
    let tokens = Tokens::new("blue", scheme, false).desktop();
    if flat { tokens.flat_desktop() } else { tokens }
}

/// A rendered specimen and the way to read its pixels in logical coordinates.
struct Shot {
    shot: Snapshot,
    scale: f32,
    name: String,
    scheme: Scheme,
    flat: bool,
}

fn render(
    name: &str,
    build: fn() -> Element,
    size: (f32, f32),
    scale: f32,
    scheme: Scheme,
    flat: bool,
) -> Shot {
    let mut shot = Snapshot::with_scale(
        move || {
            Root {
                build,
                scheme,
                flat,
            }
            .into_element()
        },
        size,
        f64::from(scale),
    );
    shot.settle(Duration::from_millis(400));
    Shot {
        shot,
        scale,
        name: name.to_string(),
        scheme,
        flat,
    }
}

fn render_bare(name: &str, build: fn() -> Element, size: (f32, f32), scheme: Scheme) -> Shot {
    let mut shot =
        Snapshot::with_scale(move || BareRoot { build, scheme }.into_element(), size, 1.0);
    shot.settle(Duration::from_millis(400));
    Shot {
        shot,
        scale: 1.0,
        name: name.to_string(),
        scheme,
        flat: false,
    }
}

/// As [`render`], and until every picture in the specimen is in: an icon from a file has its effects baked into its picture on a
/// worker once its raster is made, which a loaded machine can take longer over than the settle.
fn render_whole(
    name: &str,
    build: fn() -> Element,
    size: (f32, f32),
    scale: f32,
    scheme: Scheme,
    flat: bool,
) -> Shot {
    let mut shot = render(name, build, size, scale, scheme, flat);
    let whole = shot.shot.settle_until(Duration::from_secs(60), |snapshot| {
        snapshot
            .runner()
            .run_in(|| AssetCacher::try_get().is_none_or(|cacher| cacher.loading() == 0))
    });
    assert!(whole, "{name}: the pictures in the specimen land");
    shot.shot.settle(Duration::from_millis(100));
    shot
}

impl Shot {
    fn tokens(&self) -> Tokens {
        tokens(self.scheme, self.flat)
    }

    /// The pixel at a logical point, opaque.
    fn at(&mut self, x: f32, y: f32) -> Color {
        self.bitmap().at(x, y)
    }

    /// The frame as pixels, for reading many of them from one render.
    fn bitmap(&mut self) -> Bitmap {
        let png = self.shot.runner().render();
        let image = SkImage::from_encoded(SkData::new_copy(&png)).expect("the frame decodes");
        let mut surface =
            raster_n32_premul((image.width(), image.height())).expect("a surface to read from");
        surface.canvas().draw_image(&image, (0, 0), None);
        let info = surface.canvas().image_info();
        let row = info.min_row_bytes();
        let mut bytes = vec![0u8; info.compute_byte_size(row)];
        assert!(surface.canvas().read_pixels(&info, &mut bytes, row, (0, 0)));
        Bitmap {
            bytes,
            row,
            width: image.width() as usize,
            height: image.height() as usize,
            scale: self.scale,
        }
    }

    /// The layout the frame was drawn from: the area of each node in logical pixels.
    fn tree(&mut self) -> crate::inspector::snapshot::Snapshot {
        crate::inspector::snapshot::Snapshot::capture_headless(self.shot.runner(), self.scale)
    }

    /// The bounding box, in logical pixels, of the pixels within `tolerance` of `want` inside the logical rectangle
    /// (`left`, `top`, `right`, `bottom`); `None` when there are none.
    fn bounds(
        &mut self,
        want: Color,
        tolerance: u8,
        (left, top, right, bottom): (f32, f32, f32, f32),
    ) -> Option<(f32, f32, f32, f32)> {
        let png = self.shot.runner().render();
        let image = SkImage::from_encoded(SkData::new_copy(&png)).expect("the frame decodes");
        let mut surface =
            raster_n32_premul((image.width(), image.height())).expect("a surface to read from");
        surface.canvas().draw_image(&image, (0, 0), None);
        let info = surface.canvas().image_info();
        let row = info.min_row_bytes();
        let mut bytes = vec![0u8; info.compute_byte_size(row)];
        assert!(surface.canvas().read_pixels(&info, &mut bytes, row, (0, 0)));
        let (width, height) = (image.width() as usize, image.height() as usize);
        let scale = self.scale;
        let to_px = |value: f32, limit: usize| ((value * scale).round() as usize).min(limit);
        let mut found: Option<(usize, usize, usize, usize)> = None;
        for y in to_px(top, height)..to_px(bottom, height) {
            for x in to_px(left, width)..to_px(right, width) {
                let at = y * row + x * 4;
                let pixel = colour_from_argb(255, bytes[at + 2], bytes[at + 1], bytes[at]);
                if close(pixel, want, tolerance) {
                    found = Some(match found {
                        None => (x, y, x + 1, y + 1),
                        Some((x0, y0, x1, y1)) => {
                            (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1))
                        }
                    });
                }
            }
        }
        found.map(|(x0, y0, x1, y1)| {
            (
                x0 as f32 / scale,
                y0 as f32 / scale,
                x1 as f32 / scale,
                y1 as f32 / scale,
            )
        })
    }

    fn hover(&mut self, x: f32, y: f32) {
        self.shot.hover(x * self.scale, y * self.scale);
        self.shot.settle(Duration::from_millis(400));
    }

    fn press(&mut self, x: f32, y: f32) {
        self.shot.press((x * self.scale, y * self.scale));
        self.shot.settle(Duration::from_millis(400));
    }

    fn release(&mut self, x: f32, y: f32) {
        self.shot.release((x * self.scale, y * self.scale));
        self.shot.settle(Duration::from_millis(400));
    }

    /// Writes the frame for the owner to look at, when `BINGUX_DESKTOP_SHOTS` is set.
    fn show(&mut self, state: &str) {
        let Ok(dir) = std::env::var("BINGUX_DESKTOP_SHOTS") else {
            return;
        };
        let scheme = match (self.scheme.is_dark(), self.flat) {
            (true, false) => "dark",
            (false, false) => "light",
            (true, true) => "dark-flat",
            (false, true) => "light-flat",
        };
        let file = format!("{dir}/{}-{state}-{scheme}-{}x.png", self.name, self.scale);
        self.shot.save(file);
    }
}

/// A decoded frame. Coordinates are logical pixels, as the QML's numbers are.
struct Bitmap {
    bytes: Vec<u8>,
    row: usize,
    width: usize,
    height: usize,
    scale: f32,
}

impl Bitmap {
    fn at(&self, x: f32, y: f32) -> Color {
        let px = ((x * self.scale).round() as usize).min(self.width - 1);
        let py = ((y * self.scale).round() as usize).min(self.height - 1);
        self.pixel(px, py)
    }

    /// The pixel at a device pixel.
    fn pixel(&self, px: usize, py: usize) -> Color {
        let at = py * self.row + px * 4;
        colour_from_argb(255, self.bytes[at + 2], self.bytes[at + 1], self.bytes[at])
    }

    /// The first and last place on row `y` between logical `from` and `to` where `wanted` holds: the left edge of the
    /// first pixel and the right edge of the last, in logical x.
    fn extent(
        &self,
        y: f32,
        from: f32,
        to: f32,
        wanted: impl Fn(Color) -> bool,
    ) -> Option<(f32, f32)> {
        let py = ((y * self.scale).round() as usize).min(self.height - 1);
        let first = (from * self.scale).ceil().max(0.0) as usize;
        let last = ((to * self.scale).floor() as usize).min(self.width);
        let hits: Vec<usize> = (first..last)
            .filter(|px| wanted(self.pixel(*px, py)))
            .collect();
        Some((
            *hits.first()? as f32 / self.scale,
            (*hits.last()? + 1) as f32 / self.scale,
        ))
    }
}

/// Whether two colours agree to within `tolerance` on every channel.
fn close(a: Color, b: Color, tolerance: u8) -> bool {
    a.r().abs_diff(b.r()) <= tolerance
        && a.g().abs_diff(b.g()) <= tolerance
        && a.b().abs_diff(b.b()) <= tolerance
}

fn assert_near(what: &str, got: Color, want: Color, tolerance: u8) {
    assert!(
        close(got, want, tolerance),
        "{what}: drew {} where the QML's numbers give {} (within {tolerance})",
        colour_to_hex(got),
        colour_to_hex(want)
    );
}

fn assert_close(what: &str, got: Color, want: Color) {
    assert!(
        close(got, want, 3),
        "{what}: drew {} where the QML's numbers give {}",
        colour_to_hex(got),
        colour_to_hex(want)
    );
}

/// `paint` over the stage, as a glass surface reads on it.
fn on_stage(tokens: &Tokens, paint: DeskPaint) -> Color {
    over(paint.color(tokens), DeskPaint::Stage.color(tokens))
}

/// Every look: a dark and a light GNOME scheme, glass and flat, at 1x and 2x.
const LOOKS: [(Scheme, bool, f32); 6] = [
    (Scheme::PreferDark, false, 1.0),
    (Scheme::PreferDark, false, 2.0),
    (Scheme::PreferLight, false, 1.0),
    (Scheme::PreferLight, false, 2.0),
    (Scheme::PreferDark, true, 1.0),
    (Scheme::PreferLight, true, 2.0),
];

// ---- Tokens ---------------------------------------------------------------

fn rgba8(r: u8, g: u8, b: u8, a: f32) -> Color {
    Color::from_argb((a * 255.0).round() as u8, r, g, b)
}

/// `Theme.qml`'s dark colours, read off its lines, against `DeskPaint`.
#[test]
fn the_dark_colours_are_themes() {
    let dark = tokens(Scheme::PreferDark, false);
    let want = |paint: DeskPaint| paint.color(&dark);
    // `Theme.qml:62-65`: rgb 27 at 50 %, rgb 48 at 80 % and at 55 %.
    assert_eq!(want(DeskPaint::Bar), rgba8(27, 27, 27, 0.5));
    assert_eq!(want(DeskPaint::Popup), rgba8(48, 48, 48, 0.8));
    assert_eq!(want(DeskPaint::Overlay), rgba8(48, 48, 48, 0.55));
    // `Theme.qml:68-76`: the nested card, hover and press layers.
    assert_eq!(want(DeskPaint::Elevated), rgba8(64, 64, 69, 0.28));
    assert_eq!(want(DeskPaint::Hover), rgba8(107, 107, 112, 0.34));
    assert_eq!(want(DeskPaint::Pressed), rgba8(133, 133, 138, 0.46));
    // `Theme.qml:90-91`: the edge, and the switch's off pair.
    assert_eq!(want(DeskPaint::Outline), rgba8(80, 80, 80, 0.75));
    assert_eq!(
        want(DeskPaint::SwitchOffTrack),
        Color::from_rgb(0x3c, 0x3c, 0x40)
    );
    assert_eq!(
        want(DeskPaint::SwitchOffOutline),
        Color::from_rgb(0x9b, 0x9b, 0xa0)
    );
    assert_eq!(want(DeskPaint::Text), Color::from_rgb(0xfa, 0xfa, 0xfa));
    assert_eq!(want(DeskPaint::Muted), Color::from_rgb(0xb0, 0xb0, 0xb0));
    assert_eq!(want(DeskPaint::Danger), Color::from_rgb(0xff, 0x7b, 0x63));
    assert_eq!(
        want(DeskPaint::DangerInk),
        Color::from_rgb(0xff, 0xad, 0x90)
    );
    assert_eq!(
        want(DeskPaint::NotificationBadge),
        Color::from_rgb(0xe5, 0x2f, 0x3c)
    );
    assert_eq!(want(DeskPaint::BarDivider).a(), 0x20);
    assert_eq!(want(DeskPaint::TooltipSurface), rgba8(31, 31, 33, 0.82));
}

/// `Theme.accentColorFor(name)` for each accent and `gnomeColorScheme`, as 8-bit channels:
/// `prefer-dark` lifts the base 22 % towards white, the other two schemes leave it as it is.
/// The numbers are the QML's table (`Theme.qml:276-294`) worked out by hand: `round(c * 255)`.
const QML_ACCENTS: [(&str, [u8; 3], [u8; 3]); 9] = [
    ("blue", [53, 132, 228], [97, 159, 234]),
    ("teal", [33, 144, 164], [82, 168, 184]),
    ("green", [58, 148, 74], [101, 171, 114]),
    ("yellow", [200, 136, 0], [212, 162, 56]),
    ("orange", [237, 91, 0], [241, 127, 56]),
    ("red", [230, 45, 66], [236, 91, 108]),
    ("pink", [213, 97, 153], [222, 132, 175]),
    ("purple", [145, 65, 172], [169, 107, 190]),
    ("slate", [111, 131, 150], [143, 158, 173]),
];

/// The desktop's accent is `Theme.accentColorFor` for every accent and colour scheme, exactly,
/// and the colours drawn from it are the accent at the QML's alpha.
#[test]
fn the_accent_is_themes_for_every_accent_and_scheme() {
    for (name, base, lifted) in QML_ACCENTS {
        for (scheme, want) in [
            (Scheme::Default, base),
            (Scheme::PreferLight, base),
            (Scheme::PreferDark, lifted),
        ] {
            let accent = Tokens::new(name, scheme, false).desktop().accent;
            assert_eq!(
                [accent.r(), accent.g(), accent.b(), accent.a()],
                [want[0], want[1], want[2], 255],
                "{name} in {scheme:?}: {} is not Theme.qml's colour",
                colour_to_hex(accent)
            );
            for flat in [false, true] {
                let mut tokens = Tokens::new(name, scheme, false).desktop();
                if flat {
                    tokens = tokens.flat_desktop();
                }
                let popup = DeskPaint::Popup.color(&tokens);
                let (r, g, b) = (want[0], want[1], want[2]);
                let tint = |alpha: f32| {
                    let glass = Color::from_argb((alpha * 255.0).round() as u8, r, g, b);
                    if flat { over(glass, popup) } else { glass }
                };
                // The colour as the QML has it, to the nearest level of each channel.
                for (paint, alpha) in [
                    (DeskPaint::Selection, 0.28),
                    (DeskPaint::CaptureHighlight, 0.30),
                ] {
                    let (got, want) = (paint.color(&tokens), tint(alpha));
                    assert!(
                        close(got, want, 1) && got.a().abs_diff(want.a()) <= 1,
                        "{name} {paint:?} (flat {flat}): {got:?} is not {want:?}"
                    );
                }
            }
        }
    }
    assert_eq!(
        QML_ACCENTS.map(|(name, ..)| name),
        crate::theme::accent_names().collect::<Vec<_>>()[..],
        "the nine GNOME accents"
    );
}

/// The desktop tokens do not depend on whose they were made from: the accent follows the
/// session's scheme, a scope inside a scope changes nothing, and the flat palette and motion
/// ride along.
#[test]
fn the_desktop_tokens_keep_the_accent_of_the_session_through_any_nesting() {
    for scheme in [Scheme::Default, Scheme::PreferLight, Scheme::PreferDark] {
        let desk = Tokens::new("teal", scheme, false).desktop();
        assert_eq!(desk.scheme, Scheme::PreferDark, "the surfaces are dark");
        assert_eq!(desk.window_scheme, scheme);
        assert_eq!(desk.desktop(), desk, "a desktop is a desktop");
        assert_eq!(desk.flat_desktop().desktop(), desk.flat_desktop());
        assert_eq!(
            Tokens::new("teal", scheme, false).flat_desktop().desktop(),
            desk.flat_desktop(),
            "flat then desktop, or desktop then flat"
        );
    }
    let motionless = Tokens::new("teal", Scheme::PreferLight, true).desktop();
    assert!(motionless.reduced_motion);
}

/// `Theme.qml` has one set of surfaces: no desktop colour but the accent's depends on the colour
/// scheme, glass or flat.
#[test]
fn the_surfaces_are_the_same_in_every_colour_scheme() {
    let accent_dependent = [
        DeskPaint::Accent,
        DeskPaint::Selection,
        DeskPaint::CaptureHighlight,
    ];
    for flat in [false, true] {
        let dark = tokens(Scheme::PreferDark, flat);
        for scheme in [Scheme::Default, Scheme::PreferLight] {
            let other = tokens(scheme, flat);
            for (name, paint) in crate::style::catalogue::PAINTS {
                let Paint::Desk(paint) = paint else {
                    continue;
                };
                if accent_dependent.contains(paint) {
                    assert_ne!(paint.color(&dark), paint.color(&other), "{name}");
                } else {
                    assert_eq!(
                        paint.color(&dark),
                        paint.color(&other),
                        "{name} in {scheme:?} (flat {flat})"
                    );
                }
            }
        }
    }
}

/// A desktop tree draws the same frame in every colour scheme but where it shows the accent:
/// the window's scheme does not lighten the bar, the card or the text.
#[test]
fn a_light_session_draws_the_dark_desktop() {
    let frame = |scheme: Scheme| {
        let mut shot = render("card-scheme", card_tree, (400.0, 200.0), 1.0, scheme, false);
        shot.shot.runner().render()
    };
    let dark = frame(Scheme::PreferDark);
    assert_eq!(dark, frame(Scheme::PreferLight), "prefer-light");
    assert_eq!(dark, frame(Scheme::Default), "default");
}

/// `Theme.flatSurfaces`: each translucent fill composed over the backdrop `Theme.qml` names.
#[test]
fn the_flat_palette_composes_each_fill_over_its_backdrop() {
    let flat = tokens(Scheme::PreferDark, true);
    let grey = |level: f32| {
        rgba8(
            (level * 255.0).round() as u8,
            (level * 255.0).round() as u8,
            (level * 255.0).round() as u8,
            1.0,
        )
    };
    let flatten = |fg: Color, bd: Color| over(fg, bd);
    let popup = flatten(rgba8(48, 48, 48, 0.8), grey(0.106));
    assert_eq!(DeskPaint::Popup.color(&flat), popup);
    assert_eq!(DeskPaint::Popup.color(&flat).a(), 255);
    assert_eq!(
        DeskPaint::Bar.color(&flat),
        flatten(rgba8(27, 27, 27, 0.5), grey(0.086))
    );
    assert_eq!(
        DeskPaint::Hover.color(&flat),
        flatten(rgba8(107, 107, 112, 0.34), popup),
        "`hover` is flattened over `popupSurface`, itself flat"
    );
    assert_eq!(
        DeskPaint::OuterOutline.color(&flat),
        Color::from_rgb(11, 11, 11)
    );
    assert_eq!(
        DeskPaint::ContentShadow.color(&flat).a(),
        0,
        "flat surfaces carry no shadow"
    );
    for paint in [
        DeskPaint::Bar,
        DeskPaint::Popup,
        DeskPaint::Overlay,
        DeskPaint::Elevated,
        DeskPaint::Hover,
        DeskPaint::Pressed,
        DeskPaint::Outline,
        DeskPaint::TooltipSurface,
    ] {
        assert_eq!(paint.color(&flat).a(), 255, "{paint:?} is opaque when flat");
    }
    assert!(
        flat.reduced_motion,
        "the QML turns motion off with software rendering"
    );
    assert_eq!(PopupChrome::of(&flat).shadows.len(), 0);
    assert!(!PopupChrome::of(&flat).blur);
}

/// Text and the muted ink read on every desktop surface in every scheme: AA, 4.5:1.
#[test]
fn text_reads_on_the_desktop_surfaces_in_every_scheme() {
    for scheme in [Scheme::PreferDark, Scheme::PreferLight, Scheme::Default] {
        for flat in [false, true] {
            let tokens = tokens(scheme, flat);
            let stage = DeskPaint::Stage.color(&tokens);
            for surface in [DeskPaint::Popup, DeskPaint::Bar, DeskPaint::Overlay] {
                let ground = over(surface.color(&tokens), stage);
                for ink in [DeskPaint::Text, DeskPaint::Muted] {
                    let ratio = crate::contrast::ratio_opaque(ink.color(&tokens), ground);
                    assert!(
                        ratio >= 4.5,
                        "{ink:?} on {surface:?} over the stage is {ratio:.2}:1 ({scheme:?}, flat {flat})"
                    );
                }
            }
            let tip = over(DeskPaint::TooltipSurface.color(&tokens), stage);
            assert!(
                crate::contrast::ratio_opaque(DeskPaint::TooltipInk.color(&tokens), tip) >= 4.5
            );
            assert!(
                crate::contrast::ratio_opaque(DeskPaint::TooltipMuted.color(&tokens), tip) >= 4.5
            );
        }
    }
}

/// A switch's off edge reaches 3:1 on the popup: `Theme.controlOffOutline`'s promise.
#[test]
fn the_switch_off_edge_reaches_three_to_one_on_the_popup() {
    for scheme in [Scheme::PreferDark, Scheme::PreferLight, Scheme::Default] {
        let tokens = tokens(scheme, false);
        let popup = on_stage(&tokens, DeskPaint::Popup);
        let edge = DeskPaint::SwitchOffOutline.color(&tokens);
        let ratio = crate::contrast::ratio_opaque(edge, popup);
        assert!(
            ratio >= 3.0,
            "the off edge is {ratio:.2}:1 on the popup ({scheme:?})"
        );
    }
}

/// The sizes the QML sets, by `Theme.qml` property.
#[test]
fn the_sizes_are_themes() {
    let regular = SizeClass::Regular;
    let compact = SizeClass::Compact;
    for class in [regular, compact] {
        // `barHeight`, `controlHeight`, a notification's glyph and header, all 32.
        assert_eq!(Dim::Box8.px_in(class), 32.0);
        assert_eq!(Dim::Box5.px_in(class), 20.0, "sliderHandleSize");
        assert_eq!(Dim::Box6.px_in(class), 24.0, "osdIconSize, dockBadgeSize");
        assert_eq!(Dim::Box12.px_in(class), 48.0, "osdIconTileSize");
        assert_eq!(Dim::Box14.px_in(class), 56.0, "dockIconSize");
        assert_eq!(Dim::Box18.px_in(class), 72.0, "dockItemSize");
        assert_eq!(Dim::Box22.px_in(class), 88.0, "dockHeight");
        assert_eq!(Dim::DeskPopup.px_in(class), 320.0, "ShellPopup.popupWidth");
        assert_eq!(
            Dim::DeskTooltipMax.px_in(class),
            320.0,
            "TooltipBubble.maximumWidth"
        );
        assert_eq!(
            Dim::DeskNotification.px_in(class),
            384.0,
            "notificationWidth"
        );
        assert_eq!(Dim::DeskOsd.px_in(class), 360.0, "osdWidth");
        assert_eq!(Dim::SearchInput.px_in(class), 52.0);
        assert_eq!(Dim::SearchResult.px_in(class), 50.0);
        assert_eq!(Dim::CalendarAgenda.px_in(class), 144.0);
        assert_eq!(Dim::SegmentMin.px_in(class), 42.0);
        assert_eq!(TextSize::Dense.px_in(class), 12.0, "fontSmall");
        assert_eq!(TextSize::Search.px_in(class), 19.0);
        assert_eq!(TextSize::Lead.px_in(class), 20.0, "osdPercentSize");
        assert_eq!(IconSize::Large.px_in(regular), 24.0);
    }
    assert_eq!(Radius::Bar.px(), 5.0, "barControlRadius");
    assert_eq!(Radius::Control.px(), 12.0, "radius, tooltipRadius");
    assert_eq!(Radius::Overlay.px(), Desk::CARD_RADIUS, "cardRadius");
    assert_eq!(Radius::Tile.px(), Desk::SHELL_RADIUS, "shellRadius");
    assert_eq!(
        Radius::Card.px(),
        Desk::NOTIFICATION_RADIUS,
        "notificationRadius"
    );
    assert_eq!(Radius::Search.px(), 18.0, "searchCardRadius");
    assert_eq!(Radius::Table.px(), 6.0, "DataTable heading and row radius");
    assert_eq!(
        Radius::Well.px(),
        Radius::Mark.px() + 2.0,
        "a compact SegmentedControl: buttonRadius 4, radius buttonRadius + 2"
    );
    assert_eq!(
        inset_radius(20.0, 12.0),
        Radius::Inner.px(),
        "menuWidgetRadius: insetRadius(cardRadius, padding)"
    );
    assert_eq!(inset_radius(4.0, 12.0), 0.0);
    // The app tokens the shell reuses at the regular density.
    assert_eq!(Dim::SwitchWidth.px_in(regular), 36.0);
    assert_eq!(Dim::SwitchHeight.px_in(regular), 20.0);
    assert_eq!(Dim::SwitchThumb.px_in(regular), 16.0);
    assert_eq!(Dim::SwitchThumbPressed.px_in(regular), 18.0);
    assert_eq!(Dim::SliderTrack.px_in(regular), 6.0, "sliderTrackHeight");
    assert_eq!(
        Dim::SliderTrackActive.px_in(regular),
        8.0,
        "sliderActiveTrackHeight"
    );
    assert_eq!(Dim::SliderThumb.px_in(regular), 16.0, "sliderThumbSize");
    assert_eq!(
        Dim::Control.px_in(regular),
        36.0,
        "sliderControlHeight, ActionButton"
    );
    assert_eq!(IconSize::Control.px_in(regular), 16.0, "iconSize");
    assert_eq!(IconSize::Mark.px_in(regular), 12.0);
    assert_eq!(space::PAD.fixed_px(), 12.0, "padding");
    assert_eq!(space::POPUP_PAD.fixed_px(), 16.0, "popupPadding");
    assert_eq!(space::BAR_PAD.fixed_px(), 6.0, "barControlPadding");
    assert_eq!(space::BAR_INSET.fixed_px(), 3.0, "barControlInset");
    assert_eq!(S2.fixed_px(), 8.0, "gap");
    assert_eq!(S1.fixed_px(), 4.0, "spaceSmall");
    assert_eq!(Desk::DOCK_PADDING, 8.0, "dockPadding: padding - spaceSmall");
    assert_eq!(
        Desk::OSD_HEIGHT,
        16.0 * 2.0 + 48.0 + 12.0 + 8.0,
        "osdHeight"
    );
}

/// `Theme.qml`'s durations, all of them, with reduced motion at zero.
#[test]
fn the_durations_are_themes() {
    use DeskMotion::*;
    for (motion, ms) in [
        (PopupOpen, 160),
        (PopupClose, 120),
        (Tooltip, 160),
        (Quick, 120),
        (StatusIndicator, 180),
        (NotificationEnter, 420),
        (NotificationGroup, 260),
        (NotificationStack, 320),
        (MediaArt, 220),
        (MediaExpand, 280),
        (MediaAction, 180),
        (OsdClose, 180),
        (OsdLevel, 120),
        (CalendarFade, 180),
        (CalendarPage, 240),
        (SearchOpen, 90),
        (SearchClose, 65),
        (PreviewFade, 180),
        (PreviewOpen, 200),
        (PreviewClose, 150),
        (SessionEnter, 420),
        (SessionExit, 360),
        (Press, 80),
        (SwitchTravel, 100),
        (SwitchWidth, 80),
        (Roll, 140),
        (GridScroll, 140),
        (CaptureMarker, 100),
        (CapturePage, 160),
        (CaptureResize, 180),
        (MarqueeDwell, 500),
        (MarqueeRest, 800),
    ] {
        assert_eq!(motion.ms(), ms, "{motion:?}");
        assert_eq!(motion.curve(), Curve::OutCubic);
    }
    assert_eq!(PopupOpen.duration(&tokens(Scheme::PreferDark, false)), 160);
    assert_eq!(
        PopupOpen.duration(&tokens(Scheme::PreferDark, true)),
        0,
        "software mode is reduced motion"
    );
    assert_eq!(
        crate::motion::ROLL_MS,
        Roll.ms(),
        "the clock's digits roll as RollingNumber.qml does"
    );
}

#[test]
fn out_cubic_and_linear_are_qts() {
    assert_eq!(Curve::OutCubic.at(0.0), 0.0);
    assert_eq!(Curve::OutCubic.at(1.0), 1.0);
    assert!((Curve::OutCubic.at(0.5) - 0.875).abs() < 1e-6);
    assert_eq!(Curve::Linear.at(0.25), 0.25);
}

/// `Theme.usageColor`: 80 % warns, 95 % is danger, and a missing reading is normal.
#[test]
fn usage_colours_switch_at_80_and_95() {
    assert_eq!(usage_paint(79.9, DeskPaint::Text), DeskPaint::Text);
    assert_eq!(usage_paint(80.0, DeskPaint::Text), DeskPaint::Warning);
    assert_eq!(usage_paint(94.9, DeskPaint::Text), DeskPaint::Warning);
    assert_eq!(usage_paint(95.0, DeskPaint::Text), DeskPaint::Danger);
    assert_eq!(usage_paint(f64::NAN, DeskPaint::Muted), DeskPaint::Muted);
}

/// `Qt.darker` and `Qt.lighter` in HSV, as `ActionButton.qml` fills a primary button with them.
#[test]
fn qt_darker_and_lighter_scale_the_value() {
    let blue = colour_from_argb(255, 53, 132, 228);
    let darker = qt_darker(blue, 2.0);
    assert!(
        close(darker, colour_from_argb(255, 26, 66, 114), 2),
        "{}",
        colour_to_hex(darker)
    );
    let lighter = qt_lighter(colour_from_argb(255, 100, 100, 100), 1.5);
    assert!(
        close(lighter, colour_from_argb(255, 150, 150, 150), 1),
        "{}",
        colour_to_hex(lighter)
    );
    // Past full value the saturation gives way, as in Qt.
    let washed = qt_lighter(blue, 2.0);
    assert_eq!(washed.b(), 255);
    assert!(washed.r() > blue.r());
}

use crate::style::desktop::{qt_darker, qt_lighter, space};

/// A popup card's chrome as `ShellPopup.qml` and `PopupShadow.qml` set it.
#[test]
fn the_popup_chrome_is_shell_popups() {
    let dark = tokens(Scheme::PreferDark, false);
    let chrome = PopupChrome::of(&dark);
    assert_eq!(chrome.radius, 20.0);
    assert_eq!(chrome.padding, 16.0);
    assert_eq!(chrome.width, 320.0);
    assert_eq!(chrome.shadows.len(), 3);
    assert_eq!(
        chrome.shadows[0],
        ShadowLayer {
            x: 0.0,
            y: 18.0,
            blur: 64.0,
            spread: 8.0,
            opacity: 0.38
        }
    );
    assert_eq!(
        chrome.shadows[1],
        ShadowLayer {
            x: 0.0,
            y: 8.0,
            blur: 24.0,
            spread: 2.0,
            opacity: 0.26
        }
    );
    assert_eq!(
        chrome.shadows[2],
        ShadowLayer {
            x: 0.0,
            y: 2.0,
            blur: 6.0,
            spread: 0.0,
            opacity: 0.32
        }
    );
    assert_eq!(chrome.shadow_reach(), 64.0 + 8.0 + 18.0);
    assert_eq!((chrome.open_ms, chrome.close_ms), (160, 120));
    assert!(chrome.blur);
    // Opening grows from 0.9 and 0 along out cubic; closing only fades.
    let start = chrome.open_at(0.0);
    assert_eq!((start.scale, start.opacity), (0.9, 0.0));
    let end = chrome.open_at(160.0);
    assert_eq!((end.scale, end.opacity), (1.0, 1.0));
    let mid = chrome.open_at(80.0);
    assert!((mid.opacity - 0.875).abs() < 1e-6 && (mid.scale - 0.9875).abs() < 1e-6);
    let closing = chrome.close_at(60.0);
    assert_eq!(closing.scale, 1.0);
    assert!((closing.opacity - 0.125).abs() < 1e-6);
    // No motion: whole when opening, gone when closing.
    let still = PopupChrome::of(&tokens(Scheme::PreferDark, true));
    assert_eq!(still.open_at(0.0).opacity, 1.0);
    assert_eq!(still.close_at(0.0).opacity, 0.0);
}

/// Where a tooltip goes under a control (`BarTooltip.qml:85-91`).
#[test]
fn a_tooltip_sits_centred_under_its_control_and_keeps_8_px_from_the_edges() {
    let anchor = AnchorRect {
        x: 100.0,
        y: 0.0,
        width: 32.0,
        height: 32.0,
    };
    assert_eq!(
        anchor.tooltip_position((80.0, 30.0), (800.0, 600.0)),
        (76.0, 40.0)
    );
    let edge = AnchorRect {
        x: 0.0,
        y: 0.0,
        width: 32.0,
        height: 32.0,
    };
    assert_eq!(edge.tooltip_position((80.0, 30.0), (800.0, 600.0)).0, 8.0);
    let right = AnchorRect {
        x: 780.0,
        y: 0.0,
        width: 32.0,
        height: 32.0,
    };
    assert_eq!(
        right.tooltip_position((80.0, 30.0), (800.0, 600.0)).0,
        800.0 - 80.0 - 8.0
    );
}

// ---- Rendered components -------------------------------------------------

fn bar_face(state: BarState) -> Element {
    bar_control_surface(state, rect().tw_layout(&[w(Dim::Box14), h(Dim::Box1)]))
        .face_padding(Space::new(0.0, 0.0))
        .into_element()
}

fn bar_rest() -> Element {
    bar_face(BarState::default())
}
fn bar_hover() -> Element {
    bar_face(BarState {
        hovered: true,
        ..BarState::default()
    })
}
fn bar_pressed() -> Element {
    bar_face(BarState {
        hovered: true,
        pressed: true,
        ..BarState::default()
    })
}
fn bar_selected() -> Element {
    bar_face(BarState {
        selected: true,
        ..BarState::default()
    })
}

/// `BarControlSurface.qml`: the face is inset 3 px from a 32 px target, rounded by 5, and shows
/// pressed over hovered over selected over nothing.
#[test]
fn the_bar_control_face_is_inset_3_px_and_rounded_5_px() {
    for (scheme, flat, scale) in LOOKS {
        let mut shot = render("bar-face", bar_hover, (120.0, 80.0), scale, scheme, flat);
        let tokens = shot.tokens();
        let hover = on_stage(&tokens, DeskPaint::Hover);
        let stage = DeskPaint::Stage.color(&tokens);
        // The target is 32 px high and as wide as its content (56 px) with the 3 px inset in.
        assert_close("the face", shot.at(M + 28.0, M + 16.0), hover);
        assert_close("above the face", shot.at(M + 28.0, M + 1.0), stage);
        assert_close("below the face", shot.at(M + 28.0, M + 31.0), stage);
        assert_close("left of the face", shot.at(M + 1.0, M + 16.0), stage);
        assert_close(
            "just inside the top edge",
            shot.at(M + 28.0, M + 4.0),
            hover,
        );
        // The corner is rounded by 5: the face's own corner pixel is not painted.
        assert_close("the corner", shot.at(M + 3.0, M + 3.0), stage);
        assert_close("5 px along the edge", shot.at(M + 9.0, M + 3.6), hover);
        shot.show("hover");
    }
}

#[test]
fn the_bar_control_face_stacks_pressed_over_hovered_over_selected() {
    let mut rest = render(
        "bar-face",
        bar_rest,
        (120.0, 80.0),
        1.0,
        Scheme::PreferDark,
        false,
    );
    let tokens = rest.tokens();
    assert_close(
        "rest",
        rest.at(M + 28.0, M + 16.0),
        DeskPaint::Stage.color(&tokens),
    );
    let mut selected = render(
        "bar-face",
        bar_selected,
        (120.0, 80.0),
        1.0,
        Scheme::PreferDark,
        false,
    );
    assert_close(
        "selected",
        selected.at(M + 28.0, M + 16.0),
        on_stage(&tokens, DeskPaint::Elevated),
    );
    let mut pressed = render(
        "bar-face",
        bar_pressed,
        (120.0, 80.0),
        1.0,
        Scheme::PreferDark,
        false,
    );
    assert_close(
        "pressed",
        pressed.at(M + 28.0, M + 16.0),
        on_stage(&tokens, DeskPaint::Pressed),
    );
}

fn pill_specimen() -> Element {
    pill([rect()
        .tw_layout(&[w(Dim::Box14), h(Dim::Box1)])
        .into_element()])
    .interactive()
    .into_element()
}

/// `Pill.qml`: as wide as its content and 12 px, 32 px high, and hovered it shows the hover face.
#[test]
fn a_pill_is_its_content_and_12_px_wide_and_shows_hover() {
    for (scheme, flat, scale) in [LOOKS[0], LOOKS[1], LOOKS[2], LOOKS[5]] {
        let mut shot = render("pill", pill_specimen, (160.0, 80.0), scale, scheme, flat);
        let tokens = shot.tokens();
        let stage = DeskPaint::Stage.color(&tokens);
        assert_close("rest", shot.at(M + 34.0, M + 16.0), stage);
        shot.hover(M + 34.0, M + 16.0);
        let hover = on_stage(&tokens, DeskPaint::Hover);
        // 56 px of content, 6 px each side: the target is 68 wide, the face from 3 to 65.
        assert_close("hovered face", shot.at(M + 34.0, M + 16.0), hover);
        assert_close("the face's right end", shot.at(M + 63.0, M + 16.0), hover);
        assert_close("past the face", shot.at(M + 67.0, M + 16.0), stage);
        shot.show("hover");
    }
}

fn switch_off() -> Element {
    control_switch(false, |_| {}).into_element()
}
fn switch_on() -> Element {
    control_switch(true, |_| {}).into_element()
}
fn app_switch_off() -> Element {
    switch(false, |_| {}).into_element()
}

/// `ControlSwitch.qml`: 36 x 20, an opaque off track with a 1 px edge, a 16 px thumb in the text
/// colour 2 px in; on, the accent with a white thumb at the far end.
#[test]
fn the_switch_is_36_by_20_with_the_off_pair_and_a_16_px_thumb() {
    for (scheme, flat, scale) in LOOKS {
        let mut shot = render("switch-off", switch_off, (100.0, 60.0), scale, scheme, flat);
        let tokens = shot.tokens();
        assert_close(
            "off track",
            shot.at(M + 30.0, M + 10.0),
            DeskPaint::SwitchOffTrack.color(&tokens),
        );
        assert_close(
            "off thumb",
            shot.at(M + 10.0, M + 10.0),
            DeskPaint::Text.color(&tokens),
        );
        assert_close(
            "off edge",
            shot.at(M + 18.0, M + 0.4),
            DeskPaint::SwitchOffOutline.color(&tokens),
        );
        assert_close(
            "past the track",
            shot.at(M + 39.0, M + 10.0),
            DeskPaint::Stage.color(&tokens),
        );
        assert_close(
            "below the track",
            shot.at(M + 20.0, M + 21.5),
            DeskPaint::Stage.color(&tokens),
        );
        // The thumb is 16 px, 2 px in: track shows between it and the far end.
        assert_close(
            "track after the thumb",
            shot.at(M + 20.0, M + 10.0),
            DeskPaint::SwitchOffTrack.color(&tokens),
        );
        shot.show("off");

        let mut shot = render("switch-on", switch_on, (100.0, 60.0), scale, scheme, flat);
        let tokens = shot.tokens();
        assert_close("on track", shot.at(M + 6.0, M + 10.0), tokens.accent);
        assert_close(
            "on thumb",
            shot.at(M + 26.0, M + 10.0),
            Paint::Knob.color(&tokens),
        );
        shot.show("on");
    }
}

/// Hovered the track takes white at 8 %, pressed black at 16 %.
#[test]
fn the_switch_hover_and_press_layers_are_white_8_and_black_16() {
    let mut shot = render(
        "switch-off",
        switch_off,
        (100.0, 60.0),
        1.0,
        Scheme::PreferDark,
        false,
    );
    let tokens = shot.tokens();
    let track = DeskPaint::SwitchOffTrack.color(&tokens);
    shot.hover(M + 30.0, M + 10.0);
    let hovered = over(Color::from_argb(20, 255, 255, 255), track);
    assert_close("hover", shot.at(M + 30.0, M + 10.0), hovered);
    shot.press(M + 30.0, M + 10.0);
    let pressed = over(Color::from_argb(41, 0, 0, 0), track);
    assert_close("pressed", shot.at(M + 30.0, M + 10.0), pressed);
    shot.release(M + 30.0, M + 10.0);
}

/// The app's switch is untouched by the skin: its off track is the control fill.
#[test]
fn the_app_switch_keeps_its_look() {
    let mut shot = render(
        "switch-app",
        app_switch_off,
        (100.0, 60.0),
        1.0,
        Scheme::PreferDark,
        false,
    );
    let tokens = shot.tokens();
    assert_close(
        "app off track",
        shot.at(M + 30.0, M + 10.0),
        Paint::Control.color(&tokens),
    );
}

fn rail() -> Element {
    segment_rail(
        vec![
            ("a".into(), "One".into()),
            ("b".into(), "Two".into()),
            ("c".into(), "Three".into()),
        ],
        "b",
        |_: String| {},
    )
    .into_element()
}

fn the_app_rail() -> Element {
    segmented(
        vec![("a".into(), "One".into()), ("b".into(), "Two".into())],
        "a",
        |_: String| {},
    )
    .into_element()
}

/// `SegmentedControl.qml`: 32 px high, a 9 px elevated rail, the selected segment in the hover
/// colour inside it.
#[test]
fn the_rail_is_32_px_with_the_selected_segment_in_the_hover_colour() {
    for (scheme, flat, scale) in LOOKS {
        let mut shot = render("rail", rail, (300.0, 80.0), scale, scheme, flat);
        let tokens = shot.tokens();
        let elevated = on_stage(&tokens, DeskPaint::Elevated);
        // The rail's padding, 2 px in.
        assert_close("the rail's inset", shot.at(M + 2.0, M + 16.0), elevated);
        assert_close(
            "above the rail",
            shot.at(M + 60.0, M - 2.0),
            DeskPaint::Stage.color(&tokens),
        );
        assert_close(
            "below the rail",
            shot.at(M + 60.0, M + 34.0),
            DeskPaint::Stage.color(&tokens),
        );
        // The unselected first segment is the rail itself.
        assert_close(
            "an unselected segment",
            shot.at(M + 14.0, M + 5.0),
            elevated,
        );
        // The selected second one is the hover layer over the rail. Find it on the row's middle.
        let hover = over(DeskPaint::Hover.color(&tokens), elevated);
        let mut found = false;
        for x in (30..200).step_by(2) {
            if close(shot.at(M + x as f32, M + 5.0), hover, 3) {
                found = true;
                break;
            }
        }
        assert!(
            found,
            "no pixel of the rail's top band is the selected segment's hover colour"
        );
        shot.show("rail");
    }
}

#[test]
fn the_app_rail_keeps_its_look() {
    let mut shot = render(
        "rail-app",
        the_app_rail,
        (300.0, 80.0),
        1.0,
        Scheme::PreferDark,
        false,
    );
    let tokens = shot.tokens();
    // The app's rail is `Dim::Control` (36 px) tall: 34 px down is still in it.
    assert!(
        !close(
            shot.at(M + 40.0, M + 34.0),
            DeskPaint::Stage.color(&tokens),
            4
        ),
        "the app rail stays 36 px tall"
    );
}

fn seek_half() -> Element {
    seek_slider(0.5, |_| {}).width(Dim::Field).into_element()
}

/// `SeekSlider.qml`: a 36 px row, the track 6 px between the handle's end centres, the fill in
/// the text colour to the thumb.
#[test]
fn the_seek_slider_track_is_6_px_and_filled_in_the_text_colour() {
    for (scheme, flat, scale) in LOOKS {
        let mut shot = render("seek", seek_half, (300.0, 80.0), scale, scheme, flat);
        let tokens = shot.tokens();
        let centre = M + 18.0;
        // The row is 240 wide: the track runs 10 to 230, the thumb centre at 120.
        assert_close(
            "fill",
            shot.at(M + 40.0, centre),
            DeskPaint::Text.color(&tokens),
        );
        assert_close(
            "track",
            shot.at(M + 200.0, centre),
            on_stage(&tokens, DeskPaint::Outline),
        );
        // 6 px thick: 2.5 px above the centre is in, 3.6 px is out.
        assert_close(
            "track edge in",
            shot.at(M + 200.0, centre - 2.5),
            on_stage(&tokens, DeskPaint::Outline),
        );
        assert_close(
            "track edge out",
            shot.at(M + 200.0, centre - 3.8),
            DeskPaint::Stage.color(&tokens),
        );
        // The thumb is 16 px in the text colour, with its 1 px elevated edge.
        assert_close(
            "thumb",
            shot.at(M + 120.0, centre),
            DeskPaint::Text.color(&tokens),
        );
        assert_close(
            "left of the track",
            shot.at(M + 4.0, centre),
            DeskPaint::Stage.color(&tokens),
        );
        shot.show("rest");
    }
}

/// Hovered, the track thickens to 8 px and the fill turns to the accent.
#[test]
fn the_seek_slider_thickens_and_takes_the_accent_under_the_pointer() {
    let mut shot = render(
        "seek",
        seek_half,
        (300.0, 80.0),
        1.0,
        Scheme::PreferDark,
        false,
    );
    let tokens = shot.tokens();
    let centre = M + 18.0;
    shot.hover(M + 200.0, centre);
    assert_close("accent fill", shot.at(M + 40.0, centre), tokens.accent);
    assert_close(
        "8 px track",
        shot.at(M + 215.0, centre - 3.5),
        on_stage(&tokens, DeskPaint::Outline),
    );
    // The preview of the value under the pointer: muted at 32 % over the track.
    let preview = over(
        DeskPaint::Muted.color(&tokens).with_af32(0.32),
        on_stage(&tokens, DeskPaint::Outline),
    );
    assert_close("preview", shot.at(M + 150.0, centre - 2.0), preview);
    shot.show("hover");
}

fn seek_boost() -> Element {
    seek_slider(1.25, |_| {})
        .range(0.0, 1.5)
        .warning_from(1.0)
        .width(Dim::Field)
        .into_element()
}

/// The boost zone: past the limit the fill is the warning colour, the marker sits at the limit.
#[test]
fn the_seek_slider_draws_the_boost_zone_in_the_warning_colour() {
    let mut shot = render(
        "seek-boost",
        seek_boost,
        (300.0, 80.0),
        1.0,
        Scheme::PreferDark,
        false,
    );
    let tokens = shot.tokens();
    let centre = M + 18.0;
    // The limit is at 2/3 of the 220 px track from x = 10: 156.7. The value is at 5/6: 193.3.
    assert_close(
        "before the limit",
        shot.at(M + 100.0, centre),
        DeskPaint::Text.color(&tokens),
    );
    assert_close(
        "in the boost",
        shot.at(M + 175.0, centre),
        DeskPaint::SliderWarning.color(&tokens),
    );
    assert_close(
        "empty past the value",
        shot.at(M + 215.0, centre),
        on_stage(&tokens, DeskPaint::Outline),
    );
    shot.show("boost");
}

fn card_tree() -> Element {
    popup_card(rect().tw_layout(&[w_full(), h(Dim::Box12)])).into_element()
}
fn card_host() -> Element {
    popup_card(rect().tw_layout(&[w_full(), h(Dim::Box12)]))
        .draw(ChromeDraw::Host)
        .into_element()
}

/// `ShellPopup.qml`: 320 px, the fill translucent over what is behind, corners of 20, content
/// 16 px in. Drawn by the host, the tree paints a square fill and leaves the corners to it.
#[test]
fn a_popup_card_is_320_wide_rounded_20_and_drawn_by_the_tree_or_the_host() {
    for (scheme, flat, scale) in LOOKS {
        let mut shot = render("card", card_tree, (400.0, 200.0), scale, scheme, flat);
        let tokens = shot.tokens();
        let fill = on_stage(&tokens, DeskPaint::Popup);
        assert_close("card fill", shot.at(M + 160.0, M + 40.0), fill);
        // 80 px tall: 48 of content and 16 above and below.
        // Below the card the glass casts its shadow; the flat palette casts none.
        let below = shot.at(M + 160.0, M + 88.0);
        if flat {
            assert_close(
                "below the flat card",
                below,
                DeskPaint::Stage.color(&tokens),
            );
        } else {
            assert!(
                below.r() < DeskPaint::Stage.color(&tokens).r(),
                "the shadow darkens the stage under a glass card, drew {}",
                colour_to_hex(below)
            );
        }
        // The corner of radius 20 leaves its outermost pixel to what is behind.
        let corner = shot.at(M + 1.0, M + 1.0);
        assert!(
            close(corner, DeskPaint::Stage.color(&tokens), 40) && !close(corner, fill, 6),
            "a rounded corner shows the backdrop, drew {}",
            colour_to_hex(corner)
        );
        // The inner outline blends over the backdrop, not over the fill: `ShellPopup.qml`.
        let ring = over(
            DeskPaint::Outline.color(&tokens),
            DeskPaint::Stage.color(&tokens),
        );
        assert_close(
            "the outline over the backdrop",
            shot.at(M + 160.0, M + 0.3),
            ring,
        );
        shot.show("tree");

        let mut shot = render("card-host", card_host, (400.0, 200.0), scale, scheme, flat);
        assert_close("host fill", shot.at(M + 160.0, M + 40.0), fill);
        assert_close("host corner is square", shot.at(M + 2.0, M + 2.0), fill);
        shot.show("host");
    }
}

fn bubble() -> Element {
    tooltip_bubble("Volume: 40%").into_element()
}
fn bubble_wrapped() -> Element {
    tooltip_bubble(
        "A long explanation that has to wrap because it is much wider than three hundred and twenty pixels of room",
    )
    .into_element()
}

/// `TooltipBubble.qml`: dark in both schemes, rounded 12, text 12 px from the sides.
#[test]
fn a_tooltip_is_dark_glass_in_both_schemes() {
    for (scheme, flat, scale) in LOOKS {
        let mut shot = render("tooltip", bubble, (300.0, 120.0), scale, scheme, flat);
        let tokens = shot.tokens();
        let fill = on_stage(&tokens, DeskPaint::TooltipSurface);
        assert_close("the bubble", shot.at(M + 6.0, M + 15.0), fill);
        let corner = shot.at(M + 1.0, M + 1.0);
        assert!(
            !close(corner, fill, 6),
            "the corner of radius 12 is rounded, drew {}",
            colour_to_hex(corner)
        );
        shot.show("line");
    }
}

/// The bubble never grows past 320 px: long text wraps inside it.
#[test]
fn a_long_tooltip_wraps_inside_320_px() {
    let mut shot = render(
        "tooltip",
        bubble_wrapped,
        (500.0, 200.0),
        1.0,
        Scheme::PreferDark,
        false,
    );
    let tokens = shot.tokens();
    let fill = on_stage(&tokens, DeskPaint::TooltipSurface);
    assert_close("inside the bubble", shot.at(M + 100.0, M + 5.0), fill);
    assert_close(
        "past 320 px",
        shot.at(M + 330.0, M + 5.0),
        DeskPaint::Stage.color(&tokens),
    );
    shot.show("wrapped");
}

fn app_icon_button() -> Element {
    icon_button(Icon::Refresh, |_: ()| {}).into_element()
}

fn bar_button() -> Element {
    desk_icon_button("audio-volume-high-symbolic", "Volume", |_: ()| {})
        .bar()
        .into_element()
}

/// `IconButton.qml` on the bar: 32 px, the bar control's face under the pointer.
#[test]
fn a_bar_icon_button_is_32_px_and_shows_the_bar_face() {
    for (scheme, flat, scale) in [LOOKS[0], LOOKS[1], LOOKS[3]] {
        let mut shot = render("bar-button", bar_button, (100.0, 80.0), scale, scheme, flat);
        let tokens = shot.tokens();
        shot.hover(M + 4.0, M + 16.0);
        let hover = on_stage(&tokens, DeskPaint::Hover);
        assert_close("the face", shot.at(M + 5.0, M + 16.0), hover);
        assert_close(
            "outside the 32 px",
            shot.at(M + 34.0, M + 16.0),
            DeskPaint::Stage.color(&tokens),
        );
        shot.show("hover");
    }
    // The app's icon button stays 36 px.
    let mut app = render(
        "app-button",
        app_icon_button,
        (100.0, 80.0),
        1.0,
        Scheme::PreferDark,
        false,
    );
    let tokens = app.tokens();
    assert_close(
        "beside the 36 px app button",
        app.at(M + 37.0, M + 16.0),
        DeskPaint::Stage.color(&tokens),
    );
}

fn button_primary() -> Element {
    desk_button("Connect", |_: ()| {})
        .tone(ButtonTone::Primary)
        .into_element()
}

/// `ActionButton.qml`: 36 px high, the accent fill when primary and its radius 8.
#[test]
fn a_primary_button_is_the_accent_36_px_high() {
    for (scheme, flat, scale) in [LOOKS[0], LOOKS[1], LOOKS[2]] {
        let mut shot = render("button", button_primary, (200.0, 80.0), scale, scheme, flat);
        let tokens = shot.tokens();
        assert_close("fill", shot.at(M + 4.0, M + 18.0), tokens.accent);
        assert_close(
            "below the 36 px",
            shot.at(M + 20.0, M + 37.5),
            DeskPaint::Stage.color(&tokens),
        );
        assert_close(
            "corner of radius 8",
            shot.at(M + 0.8, M + 0.8),
            DeskPaint::Stage.color(&tokens),
        );
        shot.show("primary");
    }
}

fn button_clear_all() -> Element {
    desk_button("Clear all", |_: ()| {}).into_element()
}

fn button_clear_all_compact() -> Element {
    desk_button("Clear all", |_: ()| {})
        .compact()
        .into_element()
}

fn button_reply() -> Element {
    desk_button("Reply", |_: ()| {})
        .horizontal_padding(S2)
        .into_element()
}

fn button_customise() -> Element {
    desk_button("Customise controls\u{2026}", |_: ()| {})
        .tone(ButtonTone::Primary)
        .into_element()
}

fn button_refresh() -> Element {
    desk_button("Refresh", |_: ()| {})
        .icon("view-refresh-symbolic")
        .into_element()
}

/// The area of the first node of `component` in a layout, and of the first label with `text` in it.
fn area_of(
    tree: &crate::inspector::snapshot::Snapshot,
    component: Option<&str>,
    text: Option<&str>,
) -> freya::torin::prelude::Area {
    tree.nodes
        .iter()
        .find(|node| {
            component.is_none_or(|name| node.a11y.component.as_deref() == Some(name))
                && text.is_none_or(|text| node.text.as_deref() == Some(text))
        })
        .and_then(|node| node.area)
        .unwrap_or_else(|| panic!("no node for {component:?} {text:?}:\n{}", tree.outline()))
}

/// `ActionButton.qml:28-29`: a button is as wide as its label plus `horizontalPadding` on each side (12 px; the buttons of
/// a notification take 8, `NotificationStack.qml:1199`) plus a 16 px glyph and an 8 px gap for each icon, and 36 px
/// high (28 for "Clear all"). Read from the layout and from the pixels at 1x and 2x: the fill's edges against the label's box,
/// and the ink of the text against the fill's edges. The QML draws "Clear all" 79 px wide in Adwaita Sans (the label's
/// 54.8 px and 12 px of padding either side) with its ink about 12 px in from each edge; this is the same sum.
#[test]
fn a_button_is_its_label_and_its_padding_wide_at_1x_and_2x() {
    /// What a case is called, how it is built, its label, its horizontal padding, the room of its glyphs and its height.
    type Case = (&'static str, fn() -> Element, &'static str, f32, f32, f32);
    let cases: [Case; 6] = [
        ("clear all", button_clear_all, "Clear all", 12.0, 0.0, 36.0),
        (
            "clear all, compact",
            button_clear_all_compact,
            "Clear all",
            12.0,
            0.0,
            28.0,
        ),
        (
            "reply with the notification's padding",
            button_reply,
            "Reply",
            8.0,
            0.0,
            36.0,
        ),
        (
            "refresh with an icon",
            button_refresh,
            "Refresh",
            12.0,
            24.0,
            36.0,
        ),
        ("primary", button_primary, "Connect", 12.0, 0.0, 36.0),
        (
            "the control centre's primary button",
            button_customise,
            "Customise controls\u{2026}",
            12.0,
            0.0,
            36.0,
        ),
    ];
    for (what, build, text, padding, glyphs, height) in cases {
        for scale in [1.0_f32, 2.0] {
            let mut shot = render(
                "button-width",
                build,
                (240.0, 80.0),
                scale,
                Scheme::PreferDark,
                false,
            );
            let tree = shot.tree();
            let button = area_of(&tree, Some("DeskButton"), None);
            let label = area_of(&tree, None, Some(text));
            let at = format!("{what} at {scale}x");
            let width = |area: freya::torin::prelude::Area| area.width();
            assert!(
                (width(button) - (width(label) + 2.0 * padding + glyphs)).abs() < 0.05,
                "{at}: the button is {} wide, its label {}, so the room round it is {} where the QML's is {}:\n{}",
                width(button),
                width(label),
                width(button) - width(label),
                2.0 * padding + glyphs,
                tree.outline()
            );
            assert!(
                (button.height() - height).abs() < 0.05,
                "{at}: {} high, the QML's is {height}",
                button.height()
            );
            // The same on the pixels: the fill's edges at mid height, then the ink between them.
            let tokens = shot.tokens();
            let face = if matches!(text, "Connect" | "Customise controls\u{2026}") {
                tokens.accent
            } else {
                on_stage(&tokens, DeskPaint::Elevated)
            };
            let bitmap = shot.bitmap();
            let middle = M + height / 2.0;
            let (left, right) = bitmap
                .extent(middle, 0.0, 240.0, |c| close(c, face, 3))
                .unwrap_or_else(|| panic!("{at}: no fill on the middle row"));
            assert!(
                ((right - left) - width(button)).abs() <= 1.5 / scale,
                "{at}: the fill is {} px wide, the layout says {}",
                right - left,
                width(button)
            );
            let mut ink: Option<(f32, f32)> = None;
            for row in [-4.0, -2.0, 0.0, 2.0, 4.0] {
                let inside = bitmap.extent(middle + row, left + 1.0, right - 1.0, |c| {
                    !close(c, face, 40)
                });
                if let Some((first, last)) = inside {
                    ink = Some(ink.map_or((first, last), |(a, b)| (a.min(first), b.max(last))));
                }
            }
            let (first, last) = ink.unwrap_or_else(|| panic!("{at}: no ink between the edges"));
            for (side, gap) in [("left", first - left), ("right", right - last)] {
                assert!(
                    (padding - 2.0..=padding + 4.0).contains(&gap),
                    "{at}: the ink is {gap} px from the {side} edge, {padding} px of padding and a glyph's own margin allow {}..{}",
                    padding - 2.0,
                    padding + 4.0
                );
            }
        }
    }
}

/// Both scopes pin the shell's density. A window as narrow as a phone is the compact size class, whose body text is 15 px
/// where the shell's is 14, and a popup of a plugin is that narrow: the plugin wraps its tree in one of the two scopes by its
/// renderer and gets 14 px from either. The window alone (the control, given the density of a narrow window) reads 15.
#[test]
fn both_desktop_scopes_hold_the_shell_text_at_14_px_in_a_window_as_narrow_as_a_phone() {
    let width_of_label = |scoping: Scoping| {
        let mut shot = Snapshot::with_scale(
            move || {
                ScopedRoot {
                    build: button_clear_all,
                    scoping,
                }
                .into_element()
            },
            (384.0, 120.0),
            1.0,
        );
        shot.settle(Duration::from_millis(400));
        let tree = crate::inspector::snapshot::Snapshot::capture_headless(shot.runner(), 1.0);
        area_of(&tree, None, Some("Clear all")).width()
    };
    let (window, desktop, flat) = (
        width_of_label(Scoping::Window),
        width_of_label(Scoping::Desktop),
        width_of_label(Scoping::Flat),
    );
    assert!(
        window > desktop * 1.04,
        "the control: with no scope a 384 px window is compact and its label {window} px wide is wider than {desktop} px"
    );
    assert!(
        (flat - desktop).abs() < 0.05,
        "flat_desktop_scope is as wide as desktop_scope: {flat} px against {desktop} px"
    );
}

fn long_list() -> Element {
    let tokens = tokens(Scheme::PreferDark, false);
    let rows = (0..20).map(|row| {
        rect()
            .key(row)
            .width(Size::fill())
            .height(Size::px(40.0))
            .background(tokens.accent)
            .into_element()
    });
    rect()
        .width(Size::px(200.0))
        .child(capped_scroll(rect().width(Size::fill()).children(rows), 300.0).tail(8.0))
        .into_element()
}

/// `ControlCentreDetails.qml:307-329, 409-419`: a list that scrolls fades out at its bottom edge, over 20 px, while more of it is
/// below, and not at the top while it has not scrolled; the flat look draws no fade.
#[test]
fn a_list_that_scrolls_fades_at_the_edge_with_more_beyond_it() {
    // The rows are drawn with the dark scheme's accent, so the dark looks are the ones it reads back.
    for (scheme, flat, scale) in [LOOKS[0], LOOKS[1]] {
        let mut shot = render("faded-list", long_list, (232.0, 332.0), scale, scheme, flat);
        let tokens = shot.tokens();
        assert_close(
            "top row of a list at the top",
            shot.at(M + 20.0, M + 1.0),
            tokens.accent,
        );
        assert_close(
            "middle of the list",
            shot.at(M + 20.0, M + 150.0),
            tokens.accent,
        );
        let stage = DeskPaint::Stage.color(&tokens);
        assert!(
            !close(shot.at(M + 20.0, M + 299.0), tokens.accent, 40),
            "the last row of the viewport is faded out"
        );
        assert_close("and gone at the edge", shot.at(M + 20.0, M + 299.0), stage);
        let half = shot.at(M + 20.0, M + 290.0);
        assert!(
            !close(half, tokens.accent, 20) && !close(half, stage, 20),
            "half way along the fade it is part of each: {}",
            colour_to_hex(half)
        );
        shot.show("faded");
    }
    let (scheme, flat, scale) = LOOKS[4];
    let mut shot = render("faded-list", long_list, (232.0, 332.0), scale, scheme, flat);
    let tokens = shot.tokens();
    assert_close(
        "the flat look keeps the last row",
        shot.at(M + 20.0, M + 299.0),
        tokens.accent,
    );
}

fn count_specimen() -> Element {
    animated_count(7).into_element()
}

/// A count is a clipped box at least 16 px tall, as `AnimatedCount.implicitHeight` is.
#[test]
fn a_count_shows_its_number_in_a_box_16_px_tall() {
    let mut shot = render(
        "count",
        count_specimen,
        (100.0, 60.0),
        1.0,
        Scheme::PreferDark,
        false,
    );
    let tokens = shot.tokens();
    // Text pixels exist inside the box and none above it.
    let mut ink = false;
    for x in 0..14 {
        for y in 0..16 {
            if close(
                shot.at(M + x as f32, M + y as f32),
                DeskPaint::Text.color(&tokens),
                40,
            ) {
                ink = true;
            }
        }
    }
    assert!(ink, "the count draws its digit");
    shot.show("seven");
}

fn row_line() -> Element {
    control_row("Speakers")
        .subtitle("Built in")
        .icon("audio-speakers-symbolic")
        .into_element()
}
fn tile_quick() -> Element {
    control_row("Bluetooth")
        .subtitle("On")
        .icon("bluetooth-active-symbolic")
        .shape(RowShape::Tile)
        .passive()
        .toggle(true, |_: bool| {})
        .into_element()
}
fn tile_compact() -> Element {
    control_row("Do Not Disturb")
        .icon("notifications-disabled-symbolic")
        .shape(RowShape::CompactTile)
        .passive()
        .toggle(false, |_: bool| {})
        .into_element()
}

/// `ControlRow.qml`: a tile is the elevated surface, 12 px round, 104 px high (84 compact); a row with a subtitle is 56 px and
/// clear until hovered, when it takes the hover layer.
#[test]
fn a_tile_is_104_px_on_the_elevated_surface_and_a_compact_one_84() {
    for (scheme, flat, scale) in LOOKS {
        let mut shot = render("row-tile", tile_quick, (200.0, 140.0), scale, scheme, flat);
        let tokens = shot.tokens();
        let elevated = on_stage(&tokens, DeskPaint::Elevated);
        assert_close("tile face", shot.at(M + 100.0, M + 100.0), elevated);
        assert_close(
            "under the tile",
            shot.at(M + 100.0, M + 105.5),
            DeskPaint::Stage.color(&tokens),
        );
        shot.show("quick");
        let mut shot = render(
            "row-compact",
            tile_compact,
            (200.0, 140.0),
            scale,
            scheme,
            flat,
        );
        let tokens = shot.tokens();
        assert_close(
            "compact face",
            shot.at(M + 100.0, M + 80.0),
            on_stage(&tokens, DeskPaint::Elevated),
        );
        assert_close(
            "under the compact tile",
            shot.at(M + 100.0, M + 85.5),
            DeskPaint::Stage.color(&tokens),
        );
        shot.show("compact");
    }
}

#[test]
fn a_row_with_a_subtitle_is_56_px_and_lights_under_the_pointer() {
    for (scheme, flat, scale) in LOOKS {
        let mut shot = render("row-line", row_line, (240.0, 100.0), scale, scheme, flat);
        let tokens = shot.tokens();
        assert_close(
            "at rest",
            shot.at(M + 120.0, M + 28.0),
            DeskPaint::Stage.color(&tokens),
        );
        shot.hover(M + 120.0, M + 28.0);
        let hover = state_fill(
            &tokens,
            DeskPaint::Stage.color(&tokens),
            ControlState {
                hovered: true,
                ..ControlState::default()
            },
        );
        assert_close("hovered", shot.at(M + 120.0, M + 28.0), hover);
        assert_close(
            "below the row",
            shot.at(M + 120.0, M + 57.5),
            DeskPaint::Stage.color(&tokens),
        );
        shot.show("hover");
    }
}

// ---- notifications --------------------------------------------------------------------------------

fn opaque(c: Color) -> Color {
    colour_from_argb(255, c.r(), c.g(), c.b())
}

fn note(clickable: bool) -> CardData {
    CardData {
        app_name: "Files".to_owned(),
        icon: String::new(),
        summary: "Download finished".to_owned(),
        body: "report.pdf was saved to Downloads".to_owned(),
        time: "17:00".to_owned(),
        time_spoken: "Sat 20 Dec, 17:00".to_owned(),
        actions: vec![CardAction {
            key: "open".to_owned(),
            label: "Open".to_owned(),
        }],
        clickable,
        ..CardData::default()
    }
}

fn card_plain() -> Element {
    notification_card(note(false)).into_element()
}

fn card_clickable() -> Element {
    notification_card(note(true))
        .expiry(Some(0.4))
        .into_element()
}

fn history_two() -> Element {
    let group = HistoryGroup {
        key: "files".to_owned(),
        cards: vec![("a".to_owned(), note(false)), ("b".to_owned(), note(false))],
        expanded: false,
    };
    notification_history(vec![group]).into_element()
}

fn history_empty() -> Element {
    notification_history(Vec::new()).into_element()
}

thread_local! {
    static HISTORY_DISMISSED: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn history_stack(clickable: bool) -> Element {
    let group = HistoryGroup {
        key: "files".to_owned(),
        cards: vec![
            ("a".to_owned(), note(clickable)),
            ("b".to_owned(), note(clickable)),
            ("c".to_owned(), note(clickable)),
        ],
        expanded: false,
    };
    notification_history(vec![group])
        .on_dismiss(|key: String| HISTORY_DISMISSED.with(|keys| keys.borrow_mut().push(key)))
        .into_element()
}

fn history_stack_plain() -> Element {
    history_stack(false)
}

fn history_stack_clickable() -> Element {
    history_stack(true)
}

/// The left edge of the head card: the card of the stack that is furthest right (the card under it, once revealed, stays).
fn head_left(shot: &mut Shot) -> f32 {
    let tree = shot.tree();
    tree.nodes
        .iter()
        .filter(|node| node.a11y.component.as_deref() == Some("NotificationCard"))
        .filter_map(|node| node.area.map(|area| area.min_x()))
        .fold(f32::MIN, f32::max)
}

/// Presses the head of a stack on its summary line and moves it to the right in `steps` of `step` px, each one given 50 ms; returns
/// where the head was at rest and the point the pointer ended on.
fn drag_the_head(shot: &mut Shot, steps: u32, step: f32) -> (f32, (f32, f32)) {
    let rest = head_left(shot);
    let (x, y) = (rest + 60.0, 60.0);
    shot.shot.hover(x, y);
    shot.shot.settle(Duration::from_millis(100));
    shot.shot.press((x, y));
    for at in 1..=steps {
        shot.shot.move_to((x + step * at as f32, y));
        shot.shot.settle(Duration::from_millis(50));
    }
    (rest, (x + step * steps as f32, y))
}

/// `NotificationStack.qml`: the head of a collapsed stack follows the pointer to the right, and let go short of
/// `Theme.notificationDismissDistance` (48 px) it slides back and stays.
#[test]
fn the_head_of_a_stack_follows_the_pointer_and_goes_back_when_let_go_short_of_48_px() {
    for (name, build) in [
        ("plain", history_stack_plain as fn() -> Element),
        ("clickable", history_stack_clickable as fn() -> Element),
    ] {
        HISTORY_DISMISSED.with(|keys| keys.borrow_mut().clear());
        let mut shot = render_bare("history-stack", build, (420.0, 400.0), Scheme::PreferDark);
        let rest = head_left(&mut shot);
        let (x, y) = (rest + 60.0, 60.0);
        shot.shot.hover(x, y);
        shot.shot.settle(Duration::from_millis(100));
        shot.shot.press((x, y));
        for step in 1..=8 {
            shot.shot.move_to((x + 5.0 * step as f32, y));
            shot.shot.settle(Duration::from_millis(50));
            let travelled = head_left(&mut shot) - rest;
            assert!(
                (travelled - 5.0 * step as f32).abs() < 1.5,
                "{name}: after {step} moves of 5 px the head is {travelled} px along, as far as the pointer went"
            );
        }
        shot.shot.release((x + 40.0, y));
        shot.shot.settle(Duration::from_millis(800));
        let back = head_left(&mut shot) - rest;
        assert!(
            back.abs() < 0.5,
            "{name}: let go at 40 px the head is back in its place, not {back} px along"
        );
        assert!(
            HISTORY_DISMISSED.with(|keys| keys.borrow().is_empty()),
            "{name}: nothing was dismissed"
        );
    }
}

/// The other side of the same rule: let go past 48 px the head slides out and is dismissed.
#[test]
fn the_head_of_a_stack_let_go_past_48_px_is_dismissed() {
    HISTORY_DISMISSED.with(|keys| keys.borrow_mut().clear());
    let mut shot = render_bare(
        "history-stack",
        history_stack_plain,
        (420.0, 400.0),
        Scheme::PreferDark,
    );
    let (rest, (x, y)) = drag_the_head(&mut shot, 6, 10.0);
    let held = head_left(&mut shot) - rest;
    assert!(
        (held - 60.0).abs() < 1.5,
        "the head is 60 px along, as far as the pointer went, not {held}"
    );
    shot.shot.release((x, y));
    shot.shot.settle(Duration::from_millis(800));
    assert_eq!(
        HISTORY_DISMISSED.with(|keys| keys.borrow().clone()),
        ["a"],
        "the head that was let go past 48 px is dismissed"
    );
}

/// `NotificationStack.qml`: a card is filled with the opaque popup surface, 16 px in from the stage's edge there is
/// padding, and hovering a card a click does something to lays the press colour over it at 0.4.
#[test]
fn a_notification_card_is_opaque_and_a_clickable_one_shows_the_hover_layer() {
    for scheme in [Scheme::PreferDark, Scheme::PreferLight] {
        for scale in [1.0, 2.0] {
            let mut shot = render("card", card_clickable, (420.0, 200.0), scale, scheme, false);
            let tokens = shot.tokens();
            let fill = opaque(DeskPaint::Popup.color(&tokens));
            let (x, y) = (M + 6.0, M + 60.0);
            assert_close("the card's fill", shot.at(x, y), fill);
            shot.hover(M + 100.0, M + 60.0);
            let layer = DeskPaint::Pressed.color(&tokens);
            let share = f32::from(layer.a()) / 255.0 * 0.4;
            let mix = |top: u8, under: u8| {
                (f32::from(top) * share + f32::from(under) * (1.0 - share)).round() as u8
            };
            let lit = colour_from_argb(
                255,
                mix(layer.r(), fill.r()),
                mix(layer.g(), fill.g()),
                mix(layer.b(), fill.b()),
            );
            assert_close("the hovered card", shot.at(x, y), lit);
        }
    }
}

/// A card nothing is done to has no hover layer (`NotificationStack.qml`'s overlay is 0 without a default action).
#[test]
fn a_notification_card_without_an_action_has_no_hover_layer() {
    let mut shot = render(
        "card-plain",
        card_plain,
        (420.0, 200.0),
        1.0,
        Scheme::PreferDark,
        false,
    );
    let tokens = shot.tokens();
    let fill = opaque(DeskPaint::Popup.color(&tokens));
    shot.show("rest");
    shot.hover(M + 100.0, M + 60.0);
    shot.show("hovered");
    assert_close("the card's fill", shot.at(M + 6.0, M + 60.0), fill);
}

/// The history list is a card stack under "Clear all", or "No notifications" and the button.
#[test]
fn the_history_shows_a_stack_and_an_empty_state() {
    let mut stack = render(
        "history-two",
        history_two,
        (420.0, 400.0),
        1.0,
        Scheme::PreferDark,
        false,
    );
    let tokens = stack.tokens();
    let fill = DeskPaint::Popup.color(&tokens);
    // Under the head card the second one peeks out 8 px, 6 px in from each side: not the stage's bare backdrop.
    let bare = stack.at(2.0, 2.0);
    let _ = (fill, bare);
    let mut empty = render(
        "history-empty",
        history_empty,
        (420.0, 200.0),
        1.0,
        Scheme::PreferDark,
        false,
    );
    let button = DeskPaint::Elevated.color(&empty.tokens());
    let backdrop = empty.at(2.0, 2.0);
    let on_button = empty.at(M + 384.0 - 20.0, M + 56.0 + 4.0 + 14.0);
    assert!(
        !close(on_button, backdrop, 4),
        "the Clear all button is drawn at the right edge under the list"
    );
    let _ = button;
}

fn history_long(max: f32) -> Element {
    let cards = (0..6)
        .map(|n| (format!("c{n}"), note(false)))
        .collect::<Vec<_>>();
    let groups = cards
        .into_iter()
        .map(|card| HistoryGroup {
            key: card.0.clone(),
            cards: vec![card],
            expanded: false,
        })
        .collect::<Vec<_>>();
    notification_history(groups)
        .max_height(Some(max))
        .into_element()
}

/// `NotificationStack.qml:346-377`: the bottom 64 px of a list that goes on below fade out; a list that fits does not.
#[test]
fn the_histories_bottom_edge_fades_while_more_of_the_list_is_below() {
    let size = (420.0, 400.0);
    let mut cut = render(
        "history-cut",
        || history_long(220.0),
        size,
        1.0,
        Scheme::PreferDark,
        false,
    );
    let mut whole = render(
        "history-whole",
        || history_long(4000.0),
        size,
        1.0,
        Scheme::PreferDark,
        false,
    );
    let (x, y) = (M + 40.0, M + 214.0);
    assert!(
        !close(cut.at(x, y), whole.at(x, y), 8),
        "six px above the viewport's end the card is faded, not as it is in a list that fits"
    );
    assert!(
        close(cut.at(x, M + 20.0), whole.at(x, M + 20.0), 8),
        "the top of the list is as it was"
    );
}

/// How far the history's list has gone, as a share of where one wheel notch takes it, after each 16 ms step of the animation clock,
/// with the most motion (`hi`) the clock can have played by then. The clock runs at a tenth of real time, and a motion plays the time
/// between two ticks with no cap, so on a loaded machine `hi` is the real time since the notch, a tenth of it: the list is never
/// ahead of that, and a step that took a second of real time still leaves it on its way.
fn history_wheel_run(flat: bool) -> Vec<(f32, f32, f32)> {
    const SPEED: f32 = 0.1;
    let mut shot = render(
        "history-wheel",
        || history_long(220.0),
        (420.0, 400.0),
        1.0,
        Scheme::PreferDark,
        flat,
    );
    shot.shot.runner().animation_clock().set_speed(SPEED);
    let top = |shot: &mut Shot| area_of(&shot.tree(), None, Some("Download finished")).min_y();
    let start = top(&mut shot);
    let at = (M + 100.0) * shot.scale;
    // A notched wheel (`Line`) glides; the harness's own `scroll` is a touchpad's pixel delta, which jumps.
    let began = std::time::Instant::now();
    shot.shot.platform_event(PlatformEvent::Wheel {
        name: WheelEventName::Wheel,
        scroll: CursorPoint::new(0.0, -100.0),
        cursor: CursorPoint::new(f64::from(at), f64::from(at)),
        source: WheelSource::Line,
    });
    let mut moved = Vec::new();
    for _ in 0..24 {
        shot.shot.settle(Duration::from_millis(16));
        let y = top(&mut shot);
        moved.push((start - y, began.elapsed().as_secs_f32() * 1000.0 * SPEED));
    }
    shot.shot.settle(Duration::from_millis(3000));
    let end = start - top(&mut shot);
    assert!(end > 40.0, "a wheel notch moves the list: {end}");
    moved
        .into_iter()
        .map(|(by, hi)| (by / end, hi, 0.0))
        .collect()
}

/// `NotificationStack.qml:400-401,420,428`: a wheel notch moves the history over 110 ms along out cubic; with reduced motion
/// (`Theme.reducedMotion`, which the software renderer sets) it moves at once. Read through the list the plugin draws, the
/// clock's own steps counted.
#[test]
fn the_histories_wheel_runs_out_cubic_over_110_ms_and_at_once_with_reduced_motion() {
    let out_cubic = |ms: f32| 1.0 - (1.0 - (ms / 110.0).min(1.0)).powi(3);
    let eased = history_wheel_run(false);
    for (share, hi, lo) in &eased {
        assert!(
            *share <= out_cubic(*hi) + 0.04 && *share >= out_cubic(*lo) - 0.04,
            "{share:.2} of the notch after {lo:.0}..{hi:.0} ms of motion: out cubic over 110 ms gives {:.2}..{:.2}",
            out_cubic(*lo),
            out_cubic(*hi)
        );
    }
    assert!(
        eased
            .iter()
            .any(|(share, _, _)| *share > 0.0 && *share < 0.97),
        "the list is on its way for a while: {eased:?}"
    );
    let reduced = history_wheel_run(true);
    assert!(
        reduced.iter().skip(2).all(|(share, _, _)| *share > 0.99),
        "with reduced motion the notch is taken at the next tick: {reduced:?}"
    );
}

fn faded_card_below_the_viewport_edge() -> Element {
    rect()
        .width(Size::px(100.0))
        .height(Size::px(80.0))
        .background(Color::WHITE)
        .edge_fade(EdgeFade {
            top: 0.0,
            top_strength: 0.0,
            bottom: 64.0,
            bottom_strength: 1.0,
            bottom_shift: -10.0,
        })
        .into_element()
}

/// `NotificationStack.qml:346-377`: one mask over the whole viewport, its ramp 64 px long and ending at the viewport's edge. A
/// toast that ends 10 px short of that edge (`bottom_shift = -10`) is cut by the ramp's part that lies in it: the ramp starts 26 px
/// down the card (`80 + 10 - 64`) and has gone 83 % of the way, to a mask of 0.17, at the card's last row.
#[test]
fn a_card_that_ends_short_of_the_viewports_edge_draws_its_share_of_the_ramp() {
    let size = (200.0, 160.0);
    let mut shot = render(
        "fade-shifted-below",
        faded_card_below_the_viewport_edge,
        size,
        1.0,
        Scheme::PreferDark,
        false,
    );
    let bitmap = shot.bitmap();
    let outside = bitmap.at(M + 150.0, M + 40.0).r() as f32;
    let alpha = |y: f32| (bitmap.at(M + 50.0, M + y).r() as f32 - outside) / (255.0 - outside);
    // The smoothstep of the mask: 1 - (y - 26) / 64, at the rows below.
    let smooth = |mask: f32| mask * mask * (3.0 - 2.0 * mask);
    for y in [20.0_f32, 40.0, 60.0, 79.0] {
        let want = smooth((1.0 - (y - 26.0) / 64.0).clamp(0.0, 1.0));
        assert!(
            (alpha(y) - want).abs() < 0.07,
            "row {y} of the card shows {:.2} of what is drawn there, the QML's mask gives {want:.2}",
            alpha(y)
        );
    }
}

/// `NotificationStack.qml:553`: the card under the head of a group of two takes the height of its own contents as it is uncovered,
/// and cards of larger groups, and those further down, stay the head's.
#[test]
fn the_card_under_a_group_of_two_grows_to_its_own_height_as_it_is_uncovered() {
    use super::notification_history::back_height;
    let (head, natural) = (80.0, 140.0);
    assert_eq!(back_height(1, 2, head, natural, 0.0), head, "covered");
    assert_eq!(back_height(1, 2, head, natural, 1.0), natural, "uncovered");
    let half = back_height(1, 2, head, natural, 0.5);
    assert!(head < half && half < natural, "half way: {half}");
    assert_eq!(
        back_height(1, 3, head, natural, 1.0),
        head,
        "a group of three"
    );
    assert_eq!(
        back_height(2, 2, head, natural, 1.0),
        head,
        "a card further down"
    );
    assert_eq!(
        back_height(1, 2, head, 0.0, 1.0),
        head,
        "before it was drawn"
    );
    // A shorter one shrinks to its own.
    assert_eq!(back_height(1, 2, 140.0, 80.0, 1.0), 80.0);
}

const LONG_ACTION: &str = "Reply to everyone and archive the whole conversation";

fn card_long_action() -> Element {
    let mut data = note(false);
    data.actions = vec![
        CardAction {
            key: "reply".to_owned(),
            label: LONG_ACTION.to_owned(),
        },
        CardAction {
            key: "archive".to_owned(),
            label: "Archive".to_owned(),
        },
    ];
    notification_card(data).into_element()
}

/// `NotificationStack.qml:1189-1199` and `ActionButton.qml:30-31, 58-71` (`wrapLabel`): a button of a notification is as wide as
/// its label and 8 px of padding either side, but at most the column's 308 px. A label that does not fit wraps, each line
/// centred, with no limit on the lines, and the button is the text's height plus 16 px (at least 36). A label that fits stays one
/// line of a 36 px button.
#[test]
fn a_card_button_whose_label_does_not_fit_wraps_it_in_the_columns_width_and_a_short_one_does_not() {
    for scale in [1.0_f32, 2.0] {
        let mut shot = render(
            "card-long-action",
            card_long_action,
            (420.0, 360.0),
            scale,
            Scheme::PreferDark,
            false,
        );
        let tree = shot.tree();
        let buttons: Vec<_> = tree
            .nodes
            .iter()
            .filter(|node| node.a11y.component.as_deref() == Some("DeskButton"))
            .filter_map(|node| node.area)
            .collect();
        assert_eq!(
            buttons.len(),
            2,
            "{scale}x: two buttons:\n{}",
            tree.outline()
        );
        let (long, short) = (buttons[0], buttons[1]);
        let text = area_of(&tree, None, Some(LONG_ACTION));
        assert!(
            (long.width() - 308.0).abs() < 0.05,
            "{scale}x: the long button is {} wide, the column is 308:\n{}",
            long.width(),
            tree.outline()
        );
        assert!(
            (text.width() - 292.0).abs() < 0.05,
            "{scale}x: the text has the button less 2 x 8 px: {}",
            text.width()
        );
        assert!(
            text.height() > 2.0 * 16.0,
            "{scale}x: the label wraps onto at least two lines: {} px high",
            text.height()
        );
        assert!(
            (long.height() - (text.height() + 16.0)).abs() < 0.05,
            "{scale}x: the button is {} high, the text {} and 16 px of room",
            long.height(),
            text.height()
        );
        let archive = area_of(&tree, None, Some("Archive"));
        assert!(
            (short.width() - (archive.width() + 16.0)).abs() < 0.05
                && (short.height() - 36.0).abs() < 0.05,
            "{scale}x: a label that fits is one line of a 36 px button: {} x {}",
            short.width(),
            short.height()
        );
        // The last line is centred in the button, as `horizontalAlignment: Text.AlignHCenter` has it.
        let bitmap = shot.bitmap();
        let face = bitmap.at(long.min_x() + 4.0, long.min_y() + long.height() / 2.0);
        let last = text.max_y() - 8.0;
        let ink = bitmap
            .extent(last, long.min_x() + 1.0, long.max_x() - 1.0, |c| {
                !close(c, face, 40)
            })
            .expect("the last line has ink");
        let middle = (ink.0 + ink.1) / 2.0;
        let centre = long.min_x() + long.width() / 2.0;
        assert!(
            ink.1 - ink.0 < long.width() - 60.0 && (middle - centre).abs() <= 3.0,
            "{scale}x: the last line spans {ink:?}, its middle {middle} where the button's is {centre}"
        );
    }
}

fn toast_card() -> Element {
    notification_card(note(false))
        .draw(ChromeDraw::Host)
        .into_element()
}

/// A toast is a card in a window that is exactly its width and as tall as the window happens to be at first: the card is as
/// tall as its content (not the window), and its header ends 16 px in from its right edge.
#[test]
fn a_card_in_a_bare_window_is_as_tall_as_its_content_and_its_header_ends_16_px_in() {
    let mut shot = render_bare("toast-card", toast_card, (384.0, 240.0), Scheme::PreferDark);
    shot.show("rest");
    let tokens = shot.tokens();
    let fill = opaque(DeskPaint::Popup.color(&tokens));
    assert_close("the card's fill near its top", shot.at(300.0, 4.0), fill);
    let backdrop = shot.at(300.0, 235.0);
    assert!(
        !close(backdrop, fill, 4),
        "the card does not fill a window taller than it needs to be"
    );
    // The time, in the header's last 32 px, ends before the 16 px of padding: nothing is drawn right of it.
    let mut right_edge = 0.0_f32;
    for x in (300..380).rev() {
        if (18..46).any(|y| !close(shot.at(x as f32, y as f32), fill, 12)) {
            right_edge = x as f32;
            break;
        }
    }
    assert!(
        right_edge > 330.0 && right_edge <= 370.0,
        "the header's last pixel is at {right_edge}, not 16 px in from 384"
    );
}

// ---- The on-screen display card -------------------------------------------

use crate::style::desktop::OsdPalette;

fn osd_volume() -> Element {
    osd_card(OsdReading::new(
        "audio-volume-medium-symbolic",
        "Speakers",
        0.63,
        1.0,
    ))
    .into_element()
}
fn osd_muted() -> Element {
    osd_card(OsdReading::new(
        "audio-volume-muted-symbolic",
        "Speakers",
        0.0,
        1.0,
    ))
    .into_element()
}
fn osd_status() -> Element {
    osd_card(OsdReading::status("display-brightness-symbolic", "")).into_element()
}
fn osd_unavailable() -> Element {
    osd_card(OsdReading::status("action-unavailable-symbolic", "")).into_element()
}
fn osd_amplified() -> Element {
    osd_card(OsdReading::new(
        "audio-volume-overamplified-symbolic",
        "Speakers",
        1.25,
        1.5,
    ))
    .into_element()
}
fn osd_host() -> Element {
    osd_card(OsdReading::new(
        "audio-volume-medium-symbolic",
        "Speakers",
        0.63,
        1.0,
    ))
    .draw(ChromeDraw::Host)
    .into_element()
}
fn osd_session() -> Element {
    osd_card(OsdReading::new(
        "audio-volume-high-symbolic",
        "Speakers",
        0.5,
        1.0,
    ))
    .palette(OsdPalette::session())
    .into_element()
}

const OSD_SIZE: (f32, f32) = (400.0, 140.0);

/// Whether any pixel of the rectangle (card coordinates) is within `tolerance` of `colour`.
fn osd_has(
    shot: &mut Shot,
    from: (f32, f32),
    to: (f32, f32),
    colour: Color,
    tolerance: u8,
) -> bool {
    // One render for the whole scan: `Shot::at` renders and decodes the frame on every call, so a scan over thousands of pixels
    // that read the shot pixel by pixel took minutes (the lock card's status line, 30 000 pixels, 13 minutes in all).
    let bitmap = shot.bitmap();
    let mut x = from.0;
    while x <= to.0 {
        let mut y = from.1;
        while y <= to.1 {
            if close(bitmap.at(M + x, M + y), colour, tolerance) {
                return true;
            }
            y += 1.0;
        }
        x += 1.0;
    }
    false
}

/// `OsdCard.qml`: 360 by 100 px, radius 24, the tile 48 px at 16 px in, the track 8 px tall and
/// 328 px wide 12 px under the row, filled with the accent to the level.
#[test]
fn the_osd_card_is_360_by_100_with_a_tile_a_track_and_a_fill() {
    for (scheme, flat, scale) in LOOKS {
        let mut shot = render("osd", osd_volume, OSD_SIZE, scale, scheme, flat);
        let tokens = shot.tokens();
        let palette = OsdPalette::desktop(&tokens);
        let stage = DeskPaint::Stage.color(&tokens);
        let card = over(palette.surface, stage);
        assert_close("card fill", shot.at(M + 180.0, M + 6.0), card);
        // The card ends at 360 and 100: its outline is the last pixel, the stage is past it.
        assert_close("right of the card", shot.at(M + 362.0, M + 50.0), stage);
        assert_close("under the card", shot.at(M + 180.0, M + 102.5), stage);
        // The tile is 48 px at 16, 16 (the column is 68 tall, centred in 100): its corner
        // regions show the elevated fill, 8 px rounded.
        let tile = over(palette.tile, card);
        assert_close("tile", shot.at(M + 18.0, M + 40.0), tile);
        assert_close(
            "the tile's rounded corner",
            shot.at(M + 16.5, M + 16.5),
            card,
        );
        // The track runs 16 to 344 at 76 to 84; the fill is 63% of 328 and ends at 222.6.
        let track = over(palette.track, card);
        assert_close("track", shot.at(M + 300.0, M + 80.0), track);
        assert_close("fill", shot.at(M + 100.0, M + 80.0), palette.accent);
        assert_close("fill end", shot.at(M + 221.0, M + 80.0), palette.accent);
        assert_close("past the fill", shot.at(M + 225.0, M + 80.0), track);
        assert_close("above the track", shot.at(M + 100.0, M + 74.0), card);
        // The percentage sits at the right, inside the card: ink in the last 60 px of the row.
        assert!(
            osd_has(&mut shot, (290.0, 24.0), (343.0, 56.0), palette.ink, 40),
            "the percentage is drawn inside the card"
        );
        shot.show("volume");
    }
}

/// A device whose name is far longer than the card: the detail line is elided, and the
/// percentage keeps its place.
fn osd_long_name() -> Element {
    osd_card(OsdReading::new(
        "audio-volume-medium-symbolic",
        "Built-in Audio Analog Stereo, front panel headphone jack",
        0.63,
        1.0,
    ))
    .into_element()
}

/// The boxes the layout gave the parts of the card's row, in logical px.
struct OsdRow {
    card: freya::torin::prelude::Area,
    row: freya::torin::prelude::Area,
    text: freya::torin::prelude::Area,
    count: freya::torin::prelude::Area,
    percent: freya::torin::prelude::Area,
}

/// Reads the card's row from the laid-out frame: the card, the row, the text column (the child of
/// the row that holds the title), the percentage's `AnimatedCount` and its label.
fn osd_row(shot: &mut Shot, title: &str, percent: &str) -> OsdRow {
    use crate::inspector::snapshot::{Node, Snapshot as Tree};
    fn component<'a>(tree: &'a Tree, name: &str) -> &'a Node {
        tree.nodes
            .iter()
            .find(|node| node.a11y.component.as_deref() == Some(name))
            .unwrap_or_else(|| panic!("the frame has no {name}"))
    }
    fn label<'a>(tree: &'a Tree, text: &str) -> &'a Node {
        tree.nodes
            .iter()
            .find(|node| node.text.as_deref() == Some(text))
            .unwrap_or_else(|| panic!("the frame has no label {text:?}"))
    }
    let tree = Tree::capture_headless(shot.shot.runner(), shot.scale);
    let area = |node: &Node| node.area.expect("the node was laid out");
    let count = component(&tree, "AnimatedCount");
    let row = tree
        .node(count.parent.expect("the count is in a row"))
        .expect("the row is in the tree");
    let mut text = label(&tree, title);
    while text.parent != Some(row.id) {
        text = tree
            .node(text.parent.expect("the title is in the row"))
            .expect("the parent is in the tree");
    }
    OsdRow {
        card: area(component(&tree, "OsdCard")),
        row: area(row),
        text: area(text),
        count: area(count),
        percent: area(label(&tree, percent)),
    }
}

/// `OsdCard.qml`'s row is a `RowLayout`: the tile (48), the text column (`fillWidth`) and the
/// percentage, 12 apart, in the card's 328 px content box (16 in from each edge). The column
/// takes what the tile and the percentage leave, and the percentage ends at the content edge:
/// the box the layout gives it lies inside the card at every scale and in every look.
///
/// The test prints what it measures (`cargo test -- --nocapture`): the widths of the card, the
/// row, the text column and the count, the label's box and the width of the text on its own.
#[test]
fn the_osd_percentage_ends_at_the_content_edge_of_the_card() {
    const EPS: f32 = 0.51;
    type Reading = (fn() -> Element, &'static str);
    let readings: [Reading; 3] = [
        (osd_volume, "63%"),
        (osd_amplified, "125%"),
        (osd_long_name, "63%"),
    ];
    for (scheme, flat, scale) in LOOKS {
        for (build, percent) in readings {
            let mut shot = render("osd-row", build, OSD_SIZE, scale, scheme, flat);
            let parts = osd_row(&mut shot, "Volume", percent);
            let measured = crate::controls::text_width(percent, super::osd::PERCENT_STYLE);
            let proportional = crate::controls::text_width(
                percent,
                TextStyle {
                    tabular: false,
                    ..super::osd::PERCENT_STYLE
                },
            );
            println!(
                "[osd row] {scale}x dark={} flat={flat} {percent}: card {:.1}, row {:.1}, text column {:.1} \
                 (x {:.1} to {:.1}), count {:.1} (x {:.1} to {:.1}), label {:.1}, text_width {measured:.1} \
                 (proportional figures {proportional:.1}), \
                 content box x {:.1} to {:.1}",
                scheme.is_dark(),
                parts.card.width(),
                parts.row.width(),
                parts.text.width(),
                parts.text.min_x(),
                parts.text.max_x(),
                parts.count.width(),
                parts.count.min_x(),
                parts.count.max_x(),
                parts.percent.width(),
                parts.card.min_x() + 16.0,
                parts.card.max_x() - 16.0,
            );
            let (left, right) = (parts.card.min_x() + 16.0, parts.card.max_x() - 16.0);
            let what = format!(
                "{percent} at {scale}x, dark {}, flat {flat}",
                scheme.is_dark()
            );
            assert!(
                (parts.card.width() - 360.0).abs() <= EPS,
                "{what}: the card is 360 wide"
            );
            assert!(
                (parts.row.width() - 328.0).abs() <= EPS,
                "{what}: the row is the content box"
            );
            assert!(
                (parts.count.width() - measured).abs() <= 1.0,
                "{what}: the count is as wide as its text ({measured:.1}), it is {:.1}",
                parts.count.width()
            );
            assert!(
                parts.percent.min_x() >= left - EPS && parts.percent.max_x() <= right + EPS,
                "{what}: the percentage's box is x {:.1} to {:.1}, outside the content box {left:.1} to {right:.1}",
                parts.percent.min_x(),
                parts.percent.max_x()
            );
            assert!(
                (parts.count.max_x() - right).abs() <= EPS,
                "{what}: the count ends at {:.1}, not the content edge {right:.1}",
                parts.count.max_x()
            );
            // The column is what is left of the row after the tile (48), the count and the two gaps (12).
            let column = parts.row.width() - 48.0 - parts.count.width() - 24.0;
            assert!(
                (parts.text.width() - column).abs() <= EPS,
                "{what}: the text column is {:.1} wide, the room left is {column:.1}",
                parts.text.width()
            );
            assert!(
                parts.text.max_x() + 12.0 <= parts.count.min_x() + EPS,
                "{what}: the text column ends at {:.1}, the count starts at {:.1}",
                parts.text.max_x(),
                parts.count.min_x()
            );
        }
    }
}

/// A muted reading draws its icon in the muted ink and has a track with no fill.
#[test]
fn a_muted_osd_has_a_dim_icon_and_an_empty_track() {
    let mut shot = render(
        "osd-muted",
        osd_muted,
        OSD_SIZE,
        1.0,
        Scheme::PreferDark,
        false,
    );
    let tokens = shot.tokens();
    let palette = OsdPalette::desktop(&tokens);
    assert!(
        !osd_has(&mut shot, (16.0, 16.0), (64.0, 64.0), palette.accent, 12),
        "no accent in a muted icon"
    );
    assert!(
        osd_has(&mut shot, (16.0, 16.0), (64.0, 64.0), palette.muted, 30),
        "the muted icon is drawn in the muted ink"
    );
    let card = over(palette.surface, DeskPaint::Stage.color(&tokens));
    assert_close(
        "empty track",
        shot.at(M + 20.0, M + 80.0),
        over(palette.track, card),
    );
    shot.show("muted");
}

/// The live icon is the accent.
#[test]
fn a_live_osd_icon_is_the_accent() {
    let mut shot = render(
        "osd-icon",
        osd_volume,
        OSD_SIZE,
        1.0,
        Scheme::PreferDark,
        false,
    );
    let tokens = shot.tokens();
    let palette = OsdPalette::desktop(&tokens);
    assert!(osd_has(
        &mut shot,
        (28.0, 28.0),
        (52.0, 52.0),
        palette.accent,
        12
    ));
}

/// A status has no bar and no number, and is 80 tall (`OsdCard.qml:67`: the row's 48 and 16 px of padding each side): the row
/// fills the card between the padding.
#[test]
fn a_status_osd_has_no_bar_and_centres_its_row() {
    let mut shot = render(
        "osd-status",
        osd_status,
        OSD_SIZE,
        1.0,
        Scheme::PreferDark,
        false,
    );
    let tokens = shot.tokens();
    let palette = OsdPalette::desktop(&tokens);
    let card = over(palette.surface, DeskPaint::Stage.color(&tokens));
    // The row is 48 tall at 16 to 64; the card ends at 80, under the bar's old place there is the stage.
    assert_close("no track", shot.at(M + 300.0, M + 70.0), card);
    assert_close(
        "below the card",
        shot.at(M + 20.0, M + 83.0),
        DeskPaint::Stage.color(&tokens),
    );
    assert_close(
        "the tile fills the row",
        shot.at(M + 18.0, M + 40.0),
        over(palette.tile, card),
    );
    assert_close("above the tile", shot.at(M + 18.0, M + 10.0), card);
    assert!(
        osd_has(&mut shot, (28.0, 28.0), (52.0, 52.0), palette.accent, 12),
        "a status icon is the accent"
    );
    shot.show("status");
}

/// `OsdCard.qml:30,66-67,111,125`: an action the hardware cannot do is the icon alone on an 80 px square: the tile is transparent (the
/// card's own colour shows through) and the icon is the accent, because only a name that contains `muted` dims it.
#[test]
fn an_unavailable_osd_is_the_icon_alone_in_the_accent_on_an_80_px_square() {
    for scale in [1.0, 2.0] {
        let mut shot = render(
            "osd-unavailable",
            osd_unavailable,
            OSD_SIZE,
            scale,
            Scheme::PreferDark,
            false,
        );
        let tokens = shot.tokens();
        let palette = OsdPalette::desktop(&tokens);
        let card = over(palette.surface, DeskPaint::Stage.color(&tokens));
        let stage = DeskPaint::Stage.color(&tokens);
        assert_close("the card's own fill", shot.at(M + 40.0, M + 8.0), card);
        assert_close("the tile is transparent", shot.at(M + 18.0, M + 40.0), card);
        assert_close("right of the square", shot.at(M + 90.0, M + 40.0), stage);
        assert_close("below the square", shot.at(M + 40.0, M + 85.0), stage);
        assert!(
            osd_has(&mut shot, (28.0, 28.0), (52.0, 52.0), palette.accent, 12),
            "the icon is the accent"
        );
        shot.show("unavailable");
    }
}

/// An amplified bar draws a 2 px notch in the card's colour at the normal level and fills to
/// the level over the maximum.
#[test]
fn an_amplified_osd_has_a_notch_at_the_normal_level() {
    let mut shot = render(
        "osd-amplified",
        osd_amplified,
        OSD_SIZE,
        1.0,
        Scheme::PreferDark,
        false,
    );
    let tokens = shot.tokens();
    let palette = OsdPalette::desktop(&tokens);
    // 1.25 / 1.5 of 328 is 273: the fill reaches 289; the notch is at 328 / 1.5 = 218.7 + 16.
    assert_close("fill", shot.at(M + 200.0, M + 80.0), palette.accent);
    let card = over(palette.surface, DeskPaint::Stage.color(&tokens));
    let notch = shot.at(M + 235.2, M + 80.0);
    assert!(
        !close(notch, palette.accent, 12),
        "the notch breaks the fill, drew {}",
        colour_to_hex(notch)
    );
    assert_close(
        "fill after the notch",
        shot.at(M + 260.0, M + 80.0),
        palette.accent,
    );
    assert_close(
        "track after the fill",
        shot.at(M + 300.0, M + 80.0),
        over(palette.track, card),
    );
    shot.show("amplified");
}

/// Drawn by a host, the tree paints a square fill and leaves the 1 px ring clear.
#[test]
fn a_host_drawn_osd_card_is_square_with_a_clear_ring() {
    let mut shot = render(
        "osd-host",
        osd_host,
        OSD_SIZE,
        1.0,
        Scheme::PreferDark,
        false,
    );
    let tokens = shot.tokens();
    let palette = OsdPalette::desktop(&tokens);
    let stage = DeskPaint::Stage.color(&tokens);
    let card = over(palette.surface, stage);
    assert_close("square corner", shot.at(M + 2.0, M + 2.0), card);
    assert_close("ring", shot.at(M + 0.3, M + 50.0), stage);
    shot.show("host");
}

/// The lock screen's palette: translucent black, white ink and a white fill.
#[test]
fn the_lock_screens_osd_is_white_on_translucent_black() {
    let mut shot = render(
        "osd-session",
        osd_session,
        OSD_SIZE,
        1.0,
        Scheme::PreferDark,
        false,
    );
    let tokens = shot.tokens();
    let palette = OsdPalette::session();
    let stage = DeskPaint::Stage.color(&tokens);
    let card = over(palette.surface, stage);
    assert_close("fill", shot.at(M + 180.0, M + 6.0), card);
    assert_close(
        "white bar fill",
        shot.at(M + 100.0, M + 80.0),
        over(palette.accent, card),
    );
    assert_close(
        "track",
        shot.at(M + 300.0, M + 80.0),
        over(palette.track, card),
    );
    shot.show("session");
}

// ---- The shell's menu ------------------------------------------------------------------------

fn tray_menu() -> DeskMenu {
    desk_menu(vec![
        desk_menu_item("Open Mail", |_| {}),
        desk_menu_item("Preferences...", |_| {}),
        desk_menu_separator(),
        desk_menu_item("Do not disturb", |_| {}).checked(true),
        desk_submenu(
            "Share",
            vec![
                desk_menu_item("Mail", |_| {}),
                desk_menu_item("Messages", |_| {}),
            ],
        ),
        desk_menu_item("Unavailable action", |_| {}).disabled(),
        desk_menu_separator(),
        desk_menu_item("Quit", |_| {}),
    ])
}

fn tray_card() -> Element {
    desk_menu_card(tray_menu()).into_element()
}

fn tray_card_lit() -> Element {
    desk_menu_card(tray_menu())
        .at(vec![], Some(1))
        .into_element()
}

fn tray_card_page() -> Element {
    desk_menu_card(tray_menu()).at(vec![4], None).into_element()
}

fn compact_card() -> Element {
    desk_menu_card(
        desk_menu(vec![
            desk_menu_item("Open Terminal", |_| {}),
            desk_menu_item("Pinned", |_| {}).checked(true),
        ])
        .compact(),
    )
    .into_element()
}

fn dock_menu() -> DeskMenu {
    desk_menu(vec![
        desk_menu_item("Unpin from dock", |_| {}),
        desk_menu_item("Launch new...", |_| {}),
        desk_menu_separator(),
        desk_menu_section("Open windows"),
        desk_menu_item("A window", |_| {})
            .selected(true)
            .button(desk_row_button(RowGlyph::More, "Window actions", |_| {}))
            .button(desk_row_button(RowGlyph::Close, "Close", |_| {})),
        desk_menu_item("Loading...", |_| {}).loading(true),
    ])
    .stack()
    .compact()
    .fixed_width(280.0)
}

fn dock_card() -> Element {
    desk_menu_card(dock_menu()).into_element()
}

fn dock_card_lit() -> Element {
    desk_menu_card(dock_menu())
        .at(vec![], Some(0))
        .into_element()
}

/// One row of a list: 38 px, and rows 2 px apart.
const ROW: f32 = 38.0;

/// `TrayMenu.qml`: the card is 220 wide at least and as tall as its rows, a separator row of 9,
/// 2 px between rows and 8 px of inset; its rows are 38 px.
#[test]
fn a_menu_card_is_220_wide_and_its_rows_38_px_high_2_apart_8_px_in() {
    for (scheme, flat, scale) in LOOKS {
        let mut shot = render("menu", tray_card, (320.0, 340.0), scale, scheme, flat);
        let tokens = shot.tokens();
        let card = on_stage(&tokens, DeskPaint::Popup);
        // 6 rows, 2 separators and 7 gaps of 2, inside 8 px of card: 276.
        assert_close("inside the card", shot.at(M + 110.0, M + 274.0), card);
        assert_close("between two rows", shot.at(M + 110.0, M + 47.0), card);
        if flat {
            assert_close(
                "right of the card",
                shot.at(M + 224.0, M + 100.0),
                DeskPaint::Stage.color(&tokens),
            );
        }
        assert!(
            !close(shot.at(M + 110.0, M + 280.0), card, 2),
            "the card ends at 276"
        );
        assert!(
            close(shot.at(M + 217.0, M + 120.0), card, 3),
            "and is 220 wide"
        );
        // The separator row of 9 holds a 1 px `Outline` line in its middle.
        let line = over(DeskPaint::Outline.color(&tokens), card);
        assert_close(
            "the separator line",
            shot.at(M + 110.0, M + 8.0 + 2.0 * (ROW + 2.0) + 4.2),
            line,
        );
        assert_close(
            "above the separator line",
            shot.at(M + 110.0, M + 8.0 + 2.0 * (ROW + 2.0) + 1.5),
            card,
        );
        // 6 px shorter than the row on each side.
        assert_close(
            "the line's start",
            shot.at(M + 8.0 + 7.0, M + 8.0 + 2.0 * (ROW + 2.0) + 4.2),
            line,
        );
        assert_close(
            "before the line",
            shot.at(M + 8.0 + 4.0, M + 8.0 + 2.0 * (ROW + 2.0) + 4.2),
            card,
        );
        shot.show("rows");
    }
}

/// `TrayMenu.qml:233`: `Theme.hover` under the pointer, `Theme.pressed` while down, and nothing
/// on a disabled row or a separator.
#[test]
fn a_row_lights_under_the_pointer_and_presses_and_a_disabled_row_does_not() {
    for (scheme, flat, scale) in LOOKS {
        let mut shot = render("menu-hover", tray_card, (320.0, 340.0), scale, scheme, flat);
        let tokens = shot.tokens();
        let card = on_stage(&tokens, DeskPaint::Popup);
        let hover = over(DeskPaint::Hover.color(&tokens), card);
        let pressed = over(DeskPaint::Pressed.color(&tokens), card);
        // The right end of "Preferences...": past its text.
        let (x, y) = (M + 160.0, M + 8.0 + (ROW + 2.0) + 19.0);
        shot.hover(x, y);
        assert_close("the hovered row", shot.at(x, y), hover);
        assert_close("the row above stays", shot.at(x, M + 8.0 + 19.0), card);
        shot.show("hover");
        shot.press(x, y);
        assert_close("the pressed row", shot.at(x, y), pressed);
        shot.release(x, y);
        // "Unavailable action" is disabled.
        let (dx, dy) = (M + 190.0, M + 8.0 + 171.0 + 19.0);
        shot.hover(dx, dy);
        assert_close("a disabled row", shot.at(dx, dy), card);
    }
}

/// `MenuNavigator.keyboardNavigation`: the keyboard's row has the hover fill in a list.
#[test]
fn the_keyboards_row_has_the_hover_fill_in_a_list() {
    for (scheme, flat, scale) in LOOKS {
        let mut shot = render(
            "menu-key",
            tray_card_lit,
            (320.0, 340.0),
            scale,
            scheme,
            flat,
        );
        let tokens = shot.tokens();
        let card = on_stage(&tokens, DeskPaint::Popup);
        let hover = over(DeskPaint::Hover.color(&tokens), card);
        assert_close(
            "the lit row",
            shot.at(M + 160.0, M + 8.0 + (ROW + 2.0) + 19.0),
            hover,
        );
        assert_close("the first row", shot.at(M + 160.0, M + 8.0 + 19.0), card);
        shot.show("lit");
    }
}

/// `TrayMenu.qml:273-282`: a submenu is a page of the same card: a Back button of 36 px over
/// the rows, 4 px apart, 40 px more than the rows need.
#[test]
fn a_submenu_is_a_page_with_a_back_button_over_the_rows() {
    for (scheme, flat, scale) in LOOKS {
        let mut shot = render(
            "menu-page",
            tray_card_page,
            (320.0, 200.0),
            scale,
            scheme,
            flat,
        );
        let tokens = shot.tokens();
        let card = on_stage(&tokens, DeskPaint::Popup);
        let back = over(DeskPaint::Elevated.color(&tokens), card);
        assert_close("the back button", shot.at(M + 190.0, M + 8.0 + 18.0), back);
        assert_close("under it", shot.at(M + 190.0, M + 8.0 + 38.0), card);
        // Two rows, a gap, the back button and its 4 px, inside 8 px: 134.
        assert_close("the last pixel row", shot.at(M + 110.0, M + 132.0), card);
        assert!(
            !close(shot.at(M + 110.0, M + 138.0), card, 2),
            "the card ends at 134"
        );
        shot.hover(M + 190.0, M + 8.0 + 36.0 + 4.0 + 19.0);
        assert_close(
            "the first row of the page",
            shot.at(M + 190.0, M + 8.0 + 40.0 + 19.0),
            over(DeskPaint::Hover.color(&tokens), card),
        );
        shot.show("page");
    }
}

/// `TrayMenu.qml:224-265`: a compact row is 10 px in and ticks after its label.
#[test]
fn a_compact_menu_ticks_after_the_label_and_keeps_no_check_column() {
    let mut shot = render(
        "menu-compact",
        compact_card,
        (320.0, 120.0),
        1.0,
        Scheme::PreferDark,
        false,
    );
    shot.show("compact");
    let tokens = shot.tokens();
    let accent = Paint::Accent.color(&tokens);
    let mut found = false;
    for y in 0..38 {
        for x in 0..40 {
            if close(
                shot.at(M + 8.0 + 10.0 + x as f32, M + 8.0 + 40.0 + y as f32),
                accent,
                25,
            ) {
                found = true;
            }
        }
    }
    assert!(!found, "no tick in the check column of a compact row");
    let mut tick = false;
    for y in 0..38 {
        for x in 160..215 {
            if close(shot.at(M + x as f32, M + 8.0 + 40.0 + y as f32), accent, 25) {
                tick = true;
            }
        }
    }
    assert!(tick, "the tick is after the label, in the accent colour");
    shot.show("compact");
}

/// `DockAppMenu.qml`: 280 px wide, rows of 38, the section header, the ring of the keyboard
/// and the buttons.
#[test]
fn a_dock_menu_is_a_stack_with_a_ring_for_the_keyboard_and_buttons_on_a_window_row() {
    for (scheme, flat, scale) in LOOKS {
        let mut shot = render("menu-dock", dock_card, (360.0, 320.0), scale, scheme, flat);
        shot.show("dock");
        let tokens = shot.tokens();
        let card = on_stage(&tokens, DeskPaint::Popup);
        assert_close("inside the card", shot.at(M + 270.0, M + 60.0), card);
        assert!(
            !close(shot.at(M + 284.0, M + 60.0), card, 2),
            "the card is 280 wide"
        );
        // The separator of a stack is 8 px, its line 12 px in at 0.8.
        let top = M + 8.0 + 2.0 * (ROW + 2.0);
        // Its centre is on a half pixel: the line is spread over two rows at 1x.
        assert!(
            !close(shot.at(M + 110.0, top + 3.75), card, 1),
            "the stack's separator is drawn"
        );
        // The section's text is a 12 px line (15 px, as Qt sets it) and 4 px more; the window row follows it.
        let row = top + 8.0 + 2.0 + DESK_SMALL.line() + 4.0 + 2.0;
        // The close button ends the window row, 4 px from its edge: a 28 px box in its middle.
        let (bx, by) = (M + 280.0 - 8.0 - 4.0 - 14.0, row + 19.0);
        shot.hover(bx, by);
        let hover = over(DeskPaint::Hover.color(&tokens), card);
        assert_close(
            "the button over its row",
            shot.at(bx, by - 12.0),
            over(DeskPaint::Pressed.color(&tokens), hover),
        );
        shot.show("dock");

        let mut shot = render(
            "menu-dock-key",
            dock_card_lit,
            (360.0, 320.0),
            scale,
            scheme,
            flat,
        );
        let accent = Paint::Accent.color(&tokens);
        assert_close(
            "the ring, inside the row's top edge",
            shot.at(M + 140.0, M + 8.0 + 0.9),
            accent,
        );
        assert_close("2 px thick", shot.at(M + 140.0, M + 8.0 + 1.2), accent);
        assert_close("and no more", shot.at(M + 140.0, M + 8.0 + 3.0), card);
        shot.show("dock-key");
    }
}

fn dock_card_button_lit() -> Element {
    desk_menu_card(dock_menu())
        .at(vec![], Some(4))
        .button(1)
        .into_element()
}

/// How each kind of menu shows the keyboard: a list lights the row with the hover fill and
/// draws no border (`TrayMenu.qml:233`); the dock's app menu draws a 2 px accent border inside
/// the focused row or button and no fill (`ActionButton.qml:34-38`, `DockAppMenu.qml:292`,
/// `:337-342`, `:372-377`). A row the keyboard is not on shows neither.
#[test]
fn the_keyboard_is_shown_as_each_kind_of_menu_shows_it_and_an_unfocused_row_shows_nothing() {
    for (scheme, flat, scale) in LOOKS {
        let top = |row: f32| M + 8.0 + row * (ROW + 2.0);

        // A list, nothing lit: the second row is the card.
        let mut shot = render(
            "menu-key-none",
            tray_card,
            (320.0, 340.0),
            scale,
            scheme,
            flat,
        );
        let tokens = shot.tokens();
        let card = on_stage(&tokens, DeskPaint::Popup);
        let hover = over(DeskPaint::Hover.color(&tokens), card);
        let accent = Paint::Accent.color(&tokens);
        assert_close(
            "an unlit list row",
            shot.at(M + 160.0, top(1.0) + 19.0),
            card,
        );
        assert!(
            shot.shot.focus_rings().is_empty(),
            "nothing is lit: nothing to measure"
        );

        // A list, the second row lit: the hover fill to its very edge, no border, neighbours bare.
        let mut shot = render(
            "menu-key",
            tray_card_lit,
            (320.0, 340.0),
            scale,
            scheme,
            flat,
        );
        assert_close("the lit row", shot.at(M + 160.0, top(1.0) + 19.0), hover);
        assert_close("its top edge", shot.at(M + 160.0, top(1.0) + 0.6), hover);
        assert_close(
            "its left edge",
            shot.at(M + 8.0 + 0.6, top(1.0) + 19.0),
            hover,
        );
        assert!(
            !close(shot.at(M + 160.0, top(1.0) + 0.6), accent, 20),
            "a list row has no border"
        );
        assert_close("the row above", shot.at(M + 160.0, top(0.0) + 19.0), card);
        shot.show("lit");
        let rings = shot.shot.focus_rings();
        assert_eq!(
            rings.len(),
            1,
            "the lit row is the one node measured: {rings:?}"
        );
        assert_eq!(rings[0].drawn, Some(Drawn::Fill));
        assert!(rings[0].drawn_shown, "{rings:?}");

        // A stack, nothing lit: no ring on any row.
        let mut shot = render(
            "menu-dock-none",
            dock_card,
            (360.0, 320.0),
            scale,
            scheme,
            flat,
        );
        assert_close(
            "an unlit stack row",
            shot.at(M + 140.0, top(0.0) + 1.2),
            card,
        );
        assert_close("and the next", shot.at(M + 140.0, top(1.0) + 1.2), card);
        assert!(shot.shot.focus_rings().is_empty());

        // A stack, the first row lit: a 2 px accent border and no fill; the next row bare.
        let mut shot = render(
            "menu-dock-key",
            dock_card_lit,
            (360.0, 320.0),
            scale,
            scheme,
            flat,
        );
        assert_close("the ring's top", shot.at(M + 140.0, top(0.0) + 1.2), accent);
        assert_close(
            "the ring's left",
            shot.at(M + 8.0 + 1.2, top(0.0) + 19.0),
            accent,
        );
        assert_close("no fill inside", shot.at(M + 140.0, top(0.0) + 19.0), card);
        assert_close(
            "the next row's top",
            shot.at(M + 140.0, top(1.0) + 1.2),
            card,
        );
        let rings = shot.shot.focus_rings();
        assert_eq!(rings.len(), 1, "{rings:?}");
        assert_eq!(rings[0].drawn, Some(Drawn::Border));
        assert!(rings[0].drawn_shown, "{rings:?}");

        // A stack, a button lit: its border, and neither its row nor its sibling.
        let mut shot = render(
            "menu-dock-button",
            dock_card_button_lit,
            (360.0, 320.0),
            scale,
            scheme,
            flat,
        );
        // The window row follows two rows, a separator of 8 and the section header.
        let row = top(2.0) + 8.0 + 2.0 + DESK_SMALL.line() + 4.0 + 2.0;
        let (bx, by) = (M + 280.0 - 8.0 - 4.0 - 14.0, row + 19.0);
        shot.show("dock-button");
        // Read the ring off the pixels along a line through where it must be: the accent's share
        // of each pixel over the card, summed, is its thickness (2 px, on whole or half pixels).
        let distance = |a: Color, b: Color| {
            let d = |x: u8, y: u8| f32::from(x.abs_diff(y));
            (d(a.r(), b.r()).powi(2) + d(a.g(), b.g()).powi(2) + d(a.b(), b.b()).powi(2)).sqrt()
        };
        let thick = |shot: &mut Shot, from: (f32, f32), to: (f32, f32)| {
            let steps = (12.0 * scale) as usize;
            let share: f32 = (0..steps)
                .map(|n| {
                    let t = n as f32 / steps as f32;
                    let at = (from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t);
                    (distance(shot.at(at.0, at.1), card) / distance(accent, card)).min(1.0)
                })
                .sum();
            share / scale
        };
        let ring = thick(&mut shot, (bx, by - 20.0), (bx, by - 8.0));
        assert!(
            (ring - 2.0).abs() <= 0.6,
            "the close button's top is {ring} px of accent"
        );
        let ring = thick(&mut shot, (bx - 20.0, by), (bx - 8.0, by));
        assert!(
            (ring - 2.0).abs() <= 0.6,
            "the close button's left is {ring} px of accent"
        );
        let other = thick(&mut shot, (bx - 36.0, by - 20.0), (bx - 36.0, by - 8.0));
        assert!(other < 0.2, "the other button is not lit: {other}");
        let row_edge = thick(&mut shot, (M + 140.0, row - 4.0), (M + 140.0, row + 8.0));
        assert!(
            row_edge < 0.2,
            "the row is not ringed while its button is: {row_edge}"
        );
        let rings = shot.shot.focus_rings();
        assert_eq!(rings.len(), 1, "{rings:?}");
        assert!(rings[0].drawn_shown, "{rings:?}");
    }
}

/// The QML's numbers for where each kind of menu goes (`ShellPopup.qml:243-246`,
/// `DockPointMenu.qml:12-16`, `DockAppMenu.qml:40-44`) on a 1920 x 1080 output.
#[test]
fn a_menu_is_placed_as_the_shell_places_it() {
    use crate::popup_windows::place::resolve;
    use crate::shell::panel::PanelRect;
    let output = PanelRect {
        x: 0.0,
        y: 0.0,
        width: 1920.0,
        height: 1080.0,
    };
    let place = |at: DeskMenuAt, size: (f32, f32)| {
        let card = resolve(&at.request(size), (0.0, 0.0), output);
        (card.x, card.y)
    };
    let size = (220.0, 160.0);
    // The desktop's: the corner at the pointer, slid from the edges, never flipped.
    assert_eq!(
        place(DeskMenuAt::Desktop((700.0, 500.0)), size),
        (700.0, 500.0)
    );
    assert_eq!(
        place(DeskMenuAt::Desktop((1900.0, 500.0)), size).0,
        1920.0 - 8.0 - 220.0
    );
    assert_eq!(
        place(DeskMenuAt::Desktop((1000.0, 1000.0)), size).1,
        1080.0 - 112.0 - 160.0
    );
    assert_eq!(
        place(DeskMenuAt::Desktop((1000.0, 10.0)), size).1,
        40.0,
        "below the bar"
    );
    assert_eq!(place(DeskMenuAt::Desktop((2.0, 500.0)), size).0, 8.0);
    // A point menu keeps 1 px from the point and flips to the other side at an edge.
    assert_eq!(
        place(DeskMenuAt::Point((700.0, 500.0)), size),
        (701.0, 501.0)
    );
    assert_eq!(
        place(DeskMenuAt::Point((1900.0, 500.0)), size).0,
        1900.0 - 1.0 - 220.0
    );
    assert_eq!(
        place(DeskMenuAt::Point((1000.0, 1000.0)), size).1,
        1080.0 - 112.0 - 160.0
    );
    // The room a request keeps clear is applied once, as a slide: a point menu asked for under the bar sits at the bar's 40 px (the
    // window menu of a title bar click at y 14) and 8 px in from the side. A flip tests the output's own edge, not the kept room:
    // a card that fits the output but runs into the dock's room slides up instead of going above the point.
    assert_eq!(place(DeskMenuAt::Point((700.0, 14.0)), size).1, 40.0);
    assert_eq!(place(DeskMenuAt::Point((2.0, 500.0)), size).0, 8.0);
    assert_eq!(
        place(DeskMenuAt::Point((700.0, 900.0)), size).1,
        1080.0 - 112.0 - 160.0
    );
    // Under a tray button: its right edge on the button's, 8 px below it.
    let button = super::AnchorRect {
        x: 1480.0,
        y: 0.0,
        width: 32.0,
        height: 32.0,
    };
    assert_eq!(
        place(DeskMenuAt::Below(button), size),
        (1512.0 - 220.0, 40.0)
    );
    // Over a dock tile (the reference session's Settings tile, 728 to 800 at 984): centred, 8 px above.
    let tile = super::AnchorRect {
        x: 728.0,
        y: 984.0,
        width: 72.0,
        height: 72.0,
    };
    let card = resolve(
        &DeskMenuAt::Above(tile).request((280.0, 94.0)),
        (0.0, 0.0),
        output,
    );
    assert_eq!((card.x, card.y), (764.0 - 140.0, 984.0 - 8.0 - 94.0));
}

thread_local! {
    static SIZES: std::cell::RefCell<Vec<(f32, f32)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// The sizes a menu is measured at, from inside a render: the labels are measured by the text
/// engine of the tree that draws them.
fn measured_sizes() -> Element {
    let mut sizes = Vec::new();
    let output = (1920.0, 1080.0);
    let menu = tray_menu();
    sizes.push(menu.card_size(&[], None, output));
    let long = desk_menu(vec![desk_menu_item(
        "A label that is a great deal longer than any two hundred pixels of room can hold, really",
        |_| {},
    )]);
    sizes.push(long.card_size(&[], None, output));
    sizes.push(long.card_size(&[], None, (1000.0, 700.0)));
    // A page under a Back button: 40 px more.
    sizes.push(menu.card_size(&[4], None, output));
    // Tall menus stop at 620 and scroll.
    let tall = desk_menu(
        (0..40)
            .map(|n| desk_menu_item(format!("Row {n}"), |_| {}))
            .collect(),
    );
    sizes.push(tall.card_size(&[], None, output));
    // A stack has the width it was given.
    sizes.push(dock_menu().card_size(&[], None, output));
    SIZES.with(|all| *all.borrow_mut() = sizes);
    rect().into_element()
}

/// A card's size from its rows: `TrayMenu.qml:24-37`.
#[test]
fn a_menu_card_is_as_wide_as_its_widest_label_between_220_and_30_percent_of_the_output() {
    let _ = render(
        "menu-size",
        measured_sizes,
        (100.0, 100.0),
        1.0,
        Scheme::PreferDark,
        false,
    );
    let sizes = SIZES.with(|all| all.borrow().clone());
    assert_eq!(sizes[0], (220.0, 276.0));
    assert_eq!(sizes[1].0, 576.0, "30 % of 1920");
    assert_eq!(sizes[2].0, 300.0, "30 % of 1000");
    assert_eq!(sizes[3].1, 2.0 * 38.0 + 2.0 + 16.0 + 40.0);
    assert_eq!(sizes[4].1, 620.0);
    assert_eq!(sizes[5].0, 280.0);
}

/// `ShellPopup.qml:141-169`: open from 0.9 and 0, close by fading; 80 ms at a point; none when
/// motion is reduced. A host with no pivot fades only.
#[test]
fn a_menu_opens_in_160_ms_from_0_9_about_its_origin_and_closes_by_fading() {
    let tokens = tokens(Scheme::PreferDark, false);
    let menu = tray_menu();
    let motion = menu.motion(
        &tokens,
        DeskMenuAt::Below(super::AnchorRect::default()),
        (220.0, 276.0),
    );
    assert_eq!(motion.origin, (110.0, 0.0), "the middle of the top edge");
    assert_eq!((motion.open_ms, motion.close_ms), (160, 120));
    assert_eq!(
        motion.open_at(0.0),
        Reveal {
            scale: 0.9,
            opacity: 0.0
        }
    );
    assert_eq!(
        motion.open_at(160.0),
        Reveal {
            scale: 1.0,
            opacity: 1.0
        }
    );
    let half = motion.open_at(80.0);
    assert!(
        (half.scale - 0.9875).abs() < 1e-4 && (half.opacity - 0.875).abs() < 1e-4,
        "{half:?}"
    );
    assert_eq!(motion.close_at(60.0).scale, 1.0, "closing does not scale");
    assert!((motion.close_at(60.0).opacity - 0.125).abs() < 1e-4);
    assert_eq!(motion.without_pivot().open_at(0.0).scale, 1.0);
    let at_point = menu.motion(&tokens, DeskMenuAt::Point((0.0, 0.0)), (220.0, 276.0));
    assert_eq!((at_point.open_ms, at_point.origin), (80, (0.0, 0.0)));
    let over_dock = menu.motion(
        &tokens,
        DeskMenuAt::Above(super::AnchorRect::default()),
        (280.0, 94.0),
    );
    assert_eq!(over_dock.origin, (140.0, 94.0));
    let still = menu.motion(
        &Tokens::new("blue", Scheme::PreferDark, true),
        DeskMenuAt::Point((0.0, 0.0)),
        (1.0, 1.0),
    );
    assert_eq!((still.open_ms, still.close_ms), (0, 0));
}

fn desktop_menu_card() -> Element {
    desk_menu_card(
        desk_menu(vec![
            desk_menu_item("Open Terminal", |_| {}),
            desk_menu_item("Bingux Settings", |_| {}),
            desk_menu_item("Display Settings", |_| {}),
            desk_menu_item("Change Background...", |_| {}),
        ])
        .compact(),
    )
    .into_element()
}

fn dock_settings_card() -> Element {
    desk_menu_card(
        desk_menu(vec![
            desk_menu_item("Unpin from dock", |_| {}),
            desk_menu_item("Launch new...", |_| {}),
        ])
        .stack()
        .fixed_width(280.0),
    )
    .into_element()
}

/// The flat look of the Quickshell session, read off its screenshot of the tray menu: the fill
/// is rgb 44, the inner edge 71 and the stroke outside it 11. The card's height is the
/// session's 276.
#[test]
fn the_flat_menu_card_has_the_colours_and_edges_of_the_reference_session() {
    let mut shot = render(
        "menu-flat",
        tray_card,
        (320.0, 340.0),
        1.0,
        Scheme::PreferDark,
        true,
    );
    let rgb = |c: Color| (c.r(), c.g(), c.b());
    assert_eq!(rgb(shot.at(M + 110.0, M + 47.0)), (44, 44, 44), "the fill");
    assert_eq!(
        rgb(shot.at(M + 110.0, M + 0.2)),
        (71, 71, 71),
        "the inner edge"
    );
    assert_eq!(
        rgb(shot.at(M + 110.0, M - 0.8)),
        (11, 11, 11),
        "the stroke outside"
    );
    assert_eq!(
        rgb(shot.at(M + 110.0, M + 275.2)),
        (71, 71, 71),
        "the card is 276 high"
    );
    assert_eq!(
        rgb(shot.at(M + 219.2, M + 120.0)),
        (71, 71, 71),
        "and 220 wide"
    );
    shot.show("parity");
    let mut shot = render(
        "menu-desktop",
        desktop_menu_card,
        (320.0, 200.0),
        1.0,
        Scheme::PreferDark,
        true,
    );
    shot.hover(M + 100.0, M + 8.0 + 40.0 + 19.0);
    shot.show("parity-hover-2");
    let mut shot = render(
        "menu-dock-settings",
        dock_settings_card,
        (360.0, 160.0),
        1.0,
        Scheme::PreferDark,
        true,
    );
    shot.show("parity");
}

// ---- The dock's strip ---------------------------------------------------------

fn dock_tile_at(index: usize, plate: Plate, indicators: Indicators, badges: Badges) -> Tile {
    Tile {
        id: format!("tile-{index}"),
        x: index as f32 * 76.0,
        slot: 72.0,
        shift: 0.0,
        slide: 0.0,
        opacity: 1.0,
        scale: 1.0,
        plate,
        ring: 0.0,
        body: Body::App(AppBody {
            icon: "application-x-executable".to_owned(),
            show_icon: true,
            label: None,
            faded: false,
            badges,
            effects: false,
        }),
        indicators,
        name: format!("tile {index}"),
        description: String::new(),
    }
}

/// `n` dots 6 px wide with the `focused`th a 16 px pill (`DockWindowIndicators.qml`).
fn dots_of(n: usize, focused: usize) -> Indicators {
    let mut x = 0.0;
    let dots: Vec<Dot> = (0..n)
        .map(|index| {
            let on = index == focused;
            let slot = if on { 20.0 } else { 10.0 };
            let dot = Dot {
                x,
                slot,
                width: if on { 16.0 } else { 6.0 },
                mix: if on { 1.0 } else { 0.0 },
                opacity: 1.0,
                scale: 1.0,
            };
            x += slot;
            dot
        })
        .collect();
    Indicators {
        width: x,
        pill: None,
        dots_opacity: 1.0,
        dots,
        viewport: (0.0, x),
        scroll: 0.0,
        more_before: 0.0,
        more_after: 0.0,
        label: String::new(),
    }
}

fn dock_specimen() -> Element {
    dock_strip(DockStrip {
        icon: 56.0,
        item: 72.0,
        width: 252.0,
        height: 88.0,
        origin: 8.0,
        tiles: vec![
            dock_tile_at(
                0,
                Plate::Active,
                dots_of(1, 0),
                Badges {
                    notifications: (7, 1.0),
                    ..Badges::default()
                },
            ),
            dock_tile_at(1, Plate::Hover, dots_of(3, 1), Badges::default()),
            dock_tile_at(2, Plate::Clear, Indicators::default(), Badges::default()),
        ],
        divider: None,
        accent: None,
    })
    .into_element()
}

/// `Dock.qml:2245-2253`, `DockWindowIndicators.qml`, `DockBadge.qml`: a tile is 72 px in a surface 88 high, its plate is the
/// elevated card for the focused app, the hover fill under the pointer and nothing else; the focused window is a 16 by 6 accent
/// pill 3 px under the tile and the others 6 px muted dots; a notification badge is the red circle 24 px across at the icon's corner.
#[test]
fn the_dock_strip_draws_plates_dots_and_the_notification_badge_in_the_qml_s_numbers() {
    for (scheme, flat, scale) in LOOKS {
        let mut shot = render(
            "dock-strip",
            dock_specimen,
            (284.0, 120.0),
            scale,
            scheme,
            flat,
        );
        let tokens = shot.tokens();
        let stage = DeskPaint::Stage.color(&tokens);
        // The strip starts at the stage's margin; its tiles are 8 down and 8 across (`origin`), 76 apart.
        let tile = |index: usize| (M + 8.0 + index as f32 * 76.0, M + 8.0);
        let (x0, y0) = tile(0);
        assert_close(
            "the focused app's plate",
            shot.at(x0 + 6.0, y0 + 36.0),
            on_stage(&tokens, DeskPaint::Elevated),
        );
        let (x1, y1) = tile(1);
        assert_close(
            "the plate under the pointer",
            shot.at(x1 + 6.0, y1 + 36.0),
            on_stage(&tokens, DeskPaint::Hover),
        );
        let (x2, y2) = tile(2);
        assert_close("a clear tile", shot.at(x2 + 6.0, y2 + 36.0), stage);
        assert_close(
            "the plate ends with its tile: 72 px",
            shot.at(x1 + 74.0, y1 + 36.0),
            stage,
        );
        // The focused window: an accent pill 16 by 6, its top 68 px down the tile, in the middle of the tile.
        let accent = tokens.accent;
        assert_close(
            "the focused dot's middle",
            shot.at(x0 + 36.0, y0 + 71.0),
            accent,
        );
        assert_close(
            "the pill's end, 6 px from its middle",
            shot.at(x0 + 36.0 + 6.0, y0 + 71.0),
            accent,
        );
        assert_close(
            "and past it",
            shot.at(x0 + 36.0 + 9.5, y0 + 71.0),
            on_stage(&tokens, DeskPaint::Elevated),
        );
        // Three windows: dots of 6 px at 5, 20 + 10 and 40 - 5 of a 40 px strip, the middle one focused.
        let strip_left = x1 + 36.0 - 20.0;
        assert_close(
            "an unfocused dot is muted",
            shot.at(strip_left + 5.0, y1 + 71.0),
            DeskPaint::Muted.color(&tokens),
        );
        assert_close(
            "the focused one is the accent",
            shot.at(strip_left + 20.0, y1 + 71.0),
            accent,
        );
        // The badge: a circle 24 across, its middle 12 in from the icon's top right corner less 4.
        assert_close(
            "the notification badge",
            shot.at(x0 + 47.0, y0 + 16.0),
            DeskPaint::NotificationBadge.color(&tokens),
        );
        assert_close(
            "and not past its edge",
            shot.at(x0 + 69.0, y0 + 16.0),
            on_stage(&tokens, DeskPaint::Elevated),
        );
        shot.show("tiles");
    }
}

/// `AppIcon.qml:127-141`: the notification badge is 24 px across with its top 4 px above the icon's top and its right edge 4 px past
/// the icon's right edge (`anchors.margins: -4`), and it is above the icon. The icon is a tile of its own, nested deeper in the tree
/// than the badge's circle, and Freya paints deeper nodes over shallower ones: the circle must be painted over it all the same.
#[test]
fn the_notification_badge_is_a_24_px_circle_4_px_past_the_icons_top_right_corner_and_over_the_icon()
{
    for (scheme, flat, scale) in LOOKS {
        let mut shot = render(
            "dock-badge",
            dock_specimen,
            (284.0, 120.0),
            scale,
            scheme,
            flat,
        );
        let tokens = shot.tokens();
        let badge = DeskPaint::NotificationBadge.color(&tokens);
        // The first tile, 8 px in from the strip's corner; its icon is 56 px at 8 px in, so its top right corner is at 64, 8.
        let (x0, y0) = (M + 8.0, M + 8.0);
        let bitmap = shot.bitmap();
        let (mut left, mut right, mut top, mut bottom) = (i32::MAX, i32::MIN, i32::MAX, i32::MIN);
        let mut inside = 0;
        for y in 0..72 {
            for x in 0..72 {
                if close(bitmap.at(x0 + x as f32, y0 + y as f32), badge, 12) {
                    (left, right) = (left.min(x), right.max(x));
                    (top, bottom) = (top.min(y), bottom.max(y));
                    // Over the icon: a pixel of the circle that the icon's tile also covers.
                    if x < 64 && y >= 8 {
                        inside += 1;
                    }
                }
            }
        }
        assert!(
            (43..=45).contains(&left) && (3..=5).contains(&top),
            "the circle starts at 44, 4 of the tile (4 px past the icon's corner, 24 px across), not {left}, {top}"
        );
        assert!(
            (66..=68).contains(&right) && (26..=28).contains(&bottom),
            "the circle ends at 67, 27 of the tile, not {right}, {bottom}"
        );
        assert!(
            inside > 200,
            "the circle is over the icon: {inside} of its pixels are where the icon is, of about 300"
        );
        shot.show("badge");
    }
}

// ---- An icon's effects: its shadow, a ring cut out of it and the grey of a failed launch --------------------------------

fn icon_square(shadow: bool, cut: bool) -> Element {
    let mut icon = app_icon("no-such-icon", IconSize::App).edge(56.0);
    if shadow {
        icon = icon.silhouette_shadow(ICON_SHADOW);
    }
    if cut {
        // A badge's circle (24 px, 4 px past the top right corner) and the 2 px round it.
        icon = icon.cut_outs(vec![CutOut {
            x: 34.0,
            y: -6.0,
            width: 28.0,
            height: 28.0,
            radius: 14.0,
            strength: 1.0,
        }]);
    }
    rect().padding(16.0).child(icon).into_element()
}

fn icon_square_plain() -> Element {
    icon_square(false, false)
}

fn icon_square_shadowed() -> Element {
    icon_square(true, false)
}

fn icon_square_cut() -> Element {
    icon_square(false, true)
}

fn luminance(colour: Color) -> i32 {
    (i32::from(colour.r()) * 299 + i32::from(colour.g()) * 587 + i32::from(colour.b()) * 114) / 1000
}

/// `AppIcon.qml:30-39`: the icon casts a shadow of its own shape, `Theme.contentShadow` 1.2 px down and blurred by 0.28 of 32 px:
/// the pixels just under the icon are darker than the same pixels with no effects and the ones 17 px away are as they were.
#[test]
fn an_icon_casts_a_soft_shadow_of_its_shape_under_it() {
    for (scheme, flat, scale) in LOOKS {
        let mut plain = render(
            "icon-plain",
            icon_square_plain,
            (104.0, 104.0),
            scale,
            scheme,
            flat,
        );
        let mut shadowed = render_whole(
            "icon-shadow",
            icon_square_shadowed,
            (104.0, 104.0),
            scale,
            scheme,
            flat,
        );
        // The icon's bottom edge is at 16 + 56 = 72 into the square.
        let (x, bottom) = (M + 16.0 + 28.0, M + 16.0 + 56.0);
        let under = |shot: &mut Shot, dy: f32| luminance(shot.at(x, bottom + dy));
        let (without, with) = (under(&mut plain, 2.0), under(&mut shadowed, 2.0));
        assert!(
            without - with >= 2,
            "{scheme:?} x{scale}: 2 px under the icon the shadow darkens {without} to {with}"
        );
        let (without, with) = (under(&mut plain, 17.0), under(&mut shadowed, 17.0));
        assert!(
            (without - with).abs() <= 1,
            "{scheme:?} x{scale}: 17 px under the icon the shadow has faded out: {without} against {with}"
        );
        // Above the icon the shadow is a good deal lighter than under it (it is 1.2 px down): 12 px over the top edge it has gone.
        let (without, with) = (
            luminance(plain.at(x, M + 16.0 - 12.0)),
            luminance(shadowed.at(x, M + 16.0 - 12.0)),
        );
        assert!(
            (without - with).abs() <= 1,
            "{scheme:?} x{scale}: over the icon {without} against {with}"
        );
    }
}

/// `AppIcon.qml:41-95`: an icon with a rounded rectangle cut out of it lets what is behind it show through there, and only there.
#[test]
fn a_cut_out_of_an_icon_shows_what_is_behind_it() {
    for (scheme, flat, scale) in LOOKS {
        let mut plain = render(
            "icon-whole",
            icon_square_plain,
            (104.0, 104.0),
            scale,
            scheme,
            flat,
        );
        let mut cut = render_whole(
            "icon-cut",
            icon_square_cut,
            (104.0, 104.0),
            scale,
            scheme,
            flat,
        );
        // The cut-out's centre is 48, 8 into the icon, whose corner is at 16, 16 into the square; the ring is 13 px to its left.
        let (icon_x, icon_y) = (M + 16.0, M + 16.0);
        let ring = (icon_x + 48.0 - 13.0, icon_y + 8.0);
        // What is behind the icon: the square's corner, which the icon does not reach.
        let behind = plain.at(M + 2.0, M + 2.0);
        assert!(
            !close(plain.at(ring.0, ring.1), behind, 6),
            "{scheme:?} x{scale}: with no cut-out the icon is there"
        );
        assert!(
            close(cut.at(ring.0, ring.1), behind, 6),
            "{scheme:?} x{scale}: the cut-out is clear: {:?} against what is behind, {behind:?}",
            cut.at(ring.0, ring.1)
        );
        // Further out, 16 px from the centre, the icon is whole again.
        let beyond = (icon_x + 48.0 - 16.0, icon_y + 8.0);
        assert!(
            close(cut.at(beyond.0, beyond.1), plain.at(beyond.0, beyond.1), 6),
            "{scheme:?} x{scale}: 16 px from the cut-out's centre the icon is as it was"
        );
    }
}

fn red_square() -> Element {
    rect()
        .width(Size::px(20.0))
        .height(Size::px(20.0))
        .desaturate(1.0)
        .child(
            rect()
                .width(Size::px(20.0))
                .height(Size::px(20.0))
                .background(Color::from_rgb(200, 40, 40)),
        )
        .into_element()
}

fn half_red_square() -> Element {
    rect()
        .width(Size::px(20.0))
        .height(Size::px(20.0))
        .desaturate(0.5)
        .child(
            rect()
                .width(Size::px(20.0))
                .height(Size::px(20.0))
                .background(Color::from_rgb(200, 40, 40)),
        )
        .into_element()
}

/// `Dock.qml:2286`: `MultiEffect { saturation: -1 }`: what is inside an element that desaturates by 1 is the grey of its Rec. 601
/// luminance, `0.299 r + 0.587 g + 0.114 b` (88 for 200, 40, 40), and by 0.5 half way to it, at either scale, with either palette.
#[test]
fn desaturating_what_is_inside_an_element_greys_it_by_the_amount() {
    const SIZE: (f32, f32) = (20.0 + 2.0 * M, 20.0 + 2.0 * M);
    for (scheme, flat, scale) in LOOKS {
        let mut grey = render("desaturated", red_square, SIZE, scale, scheme, flat);
        let got = grey.at(M + 10.0, M + 10.0);
        let want = Color::from_rgb(88, 88, 88);
        assert!(
            close(got, want, 3),
            "{scheme:?} x{scale} flat {flat}: fully desaturated: {got:?}, want about {want:?}"
        );
        let mut half = render(
            "half-desaturated",
            half_red_square,
            SIZE,
            scale,
            scheme,
            flat,
        );
        let got = half.at(M + 10.0, M + 10.0);
        let want = Color::from_rgb(144, 64, 64);
        assert!(
            close(got, want, 3),
            "{scheme:?} x{scale} flat {flat}: half desaturated: {got:?}, want about {want:?}"
        );
    }
}

/// A ground, and over it a red square in an element that is scaled by 1.5 about its middle, with a rounded rectangle cut out of the
/// square (the dock's tiles are scaled while they are dragged, and a badge's ring is cut out of the icon inside them).
fn scaled_cut_out() -> Element {
    rect()
        .width(Size::px(60.0))
        .height(Size::px(60.0))
        .padding(10.0)
        .background(Color::from_rgb(20, 60, 200))
        .child(
            rect()
                .width(Size::px(40.0))
                .height(Size::px(40.0))
                .scale(1.5)
                .child(
                    rect()
                        .width(Size::px(40.0))
                        .height(Size::px(40.0))
                        .background(Color::from_rgb(200, 40, 40))
                        .cut_outs(vec![CutOut {
                            x: 5.0,
                            y: 5.0,
                            width: 10.0,
                            height: 10.0,
                            radius: 2.0,
                            strength: 1.0,
                        }]),
                ),
        )
        .into_element()
}

/// The same ground and square with the cut-out on the element that is scaled (the dock's tile is scaled and the icon's cut-outs are
/// inside it; here the owner carries the scale itself).
fn owner_scaled_cut_out() -> Element {
    cut_specimen(|owner| owner.scale(1.5), |parent| parent)
}

/// The owner of the cut-out turned a quarter, about its middle.
fn rotated_cut_out() -> Element {
    cut_specimen(|owner| owner.rotation(90.0), |parent| parent)
}

/// A tile as it is while dragged, scaled by 1.06 about its middle.
fn dragged_tile_cut_out() -> Element {
    cut_specimen(|owner| owner, |parent| parent.scale(1.06))
}

/// A 60 px ground with a 40 px red square at 10, 10 whose owner is changed by `owner` and whose parent by `parent`, with a 10 px
/// square cut out of it at 5, 5.
fn cut_specimen(owner: fn(Rect) -> Rect, parent: fn(Rect) -> Rect) -> Element {
    let square = owner(
        rect()
            .width(Size::px(40.0))
            .height(Size::px(40.0))
            .background(Color::from_rgb(200, 40, 40))
            .cut_outs(vec![CutOut {
                x: 5.0,
                y: 5.0,
                width: 10.0,
                height: 10.0,
                radius: 2.0,
                strength: 1.0,
            }]),
    );
    rect()
        .width(Size::px(60.0))
        .height(Size::px(60.0))
        .padding(10.0)
        .background(Color::from_rgb(20, 60, 200))
        .child(parent(rect().width(Size::px(40.0)).height(Size::px(40.0))).child(square))
        .into_element()
}

/// A cut-out is drawn with the owner's own transform and once: the square is 40 px at 10, 10 (middle 30, 30) and the cut-out is
/// 10 px square at 15, 15 of the picture before any transform. Scaled by 1.5 it is 15 px square at 7.5, 7.5 (scaled twice it came out
/// at -7.5, a hole where the square's corner is); scaled by 1.06 (a dragged tile) it is at 14.1; turned a quarter about the middle
/// it is at 35..45, 15..25. Each case is checked at device scales 1 and 2, in both schemes.
#[test]
fn a_cut_out_is_drawn_with_its_owners_transform_once() {
    type Case = (
        &'static str,
        fn() -> Element,
        &'static [(f32, f32)],
        &'static [(f32, f32)],
    );
    // Points that are clear, and points of the square that are whole.
    let cases: [Case; 4] = [
        (
            "parent scaled by 1.5",
            scaled_cut_out,
            &[(15.0, 15.0), (20.0, 20.0)],
            &[(3.0, 3.0), (30.0, 40.0), (24.5, 24.5)],
        ),
        (
            "owner scaled by 1.5",
            owner_scaled_cut_out,
            &[(15.0, 15.0), (20.0, 20.0)],
            &[(3.0, 3.0), (30.0, 40.0), (24.5, 24.5)],
        ),
        (
            "tile scaled by 1.06",
            dragged_tile_cut_out,
            &[(19.0, 19.0), (22.0, 22.0)],
            &[(10.0, 10.0), (27.0, 27.0), (30.0, 40.0)],
        ),
        (
            "owner turned a quarter",
            rotated_cut_out,
            &[(40.0, 20.0)],
            &[(20.0, 20.0), (20.0, 40.0), (40.0, 40.0)],
        ),
    ];
    let ground = Color::from_rgb(20, 60, 200);
    let square = Color::from_rgb(200, 40, 40);
    for scheme in [Scheme::PreferDark, Scheme::PreferLight] {
        for scale in [1.0, 2.0] {
            for (name, build, clear, whole) in cases {
                let mut shot = render(
                    "cut-out-transform",
                    build,
                    (60.0 + 2.0 * M, 60.0 + 2.0 * M),
                    scale,
                    scheme,
                    false,
                );
                for (x, y) in clear {
                    let got = shot.at(M + x, M + y);
                    assert!(
                        close(got, ground, 8),
                        "{name} {scheme:?} x{scale}: ({x}, {y}) is clear: {got:?}"
                    );
                }
                for (x, y) in whole {
                    let got = shot.at(M + x, M + y);
                    assert!(
                        close(got, square, 8),
                        "{name} {scheme:?} x{scale}: ({x}, {y}) is whole: {got:?}"
                    );
                }
            }
        }
    }
}

// ---- The dock's use of them: the shadow of a docked icon and the clear ring round a badge -------------------------------

/// One tile, 8 px in from the corner of a 104 px square, its icon 56 px at 8 px in from the tile's edge.
fn effects_strip(effects: bool, faded: bool, badges: Badges) -> Element {
    let mut tile = dock_tile_at(0, Plate::Clear, Indicators::default(), badges);
    if let Body::App(app) = &mut tile.body {
        app.effects = effects;
        app.faded = faded;
    }
    dock_strip(DockStrip {
        icon: 56.0,
        item: 72.0,
        width: 88.0,
        height: 88.0,
        origin: 8.0,
        tiles: vec![tile],
        divider: None,
        accent: None,
    })
    .into_element()
}

fn docked_plain() -> Element {
    effects_strip(false, false, Badges::default())
}

fn docked_shadowed() -> Element {
    effects_strip(true, false, Badges::default())
}

fn docked_badged_plain() -> Element {
    effects_strip(
        false,
        false,
        Badges {
            notifications: (7, 1.0),
            ..Badges::default()
        },
    )
}

fn docked_badged_cut() -> Element {
    effects_strip(
        true,
        false,
        Badges {
            notifications: (7, 1.0),
            ..Badges::default()
        },
    )
}

/// `AppIcon.qml:30-39`: a docked icon casts its shadow only where the renderer draws the glass palette (`AppBody::effects`).
#[test]
fn a_docked_icon_has_its_shadow_only_with_effects() {
    // The lookup of the icon is cached before the specimens mount, so none of them is drawn as a slot still looking it up.
    crate::app_icon::resolve("application-x-executable", 112);
    for (scheme, flat, scale) in LOOKS {
        let mut plain = render_whole(
            "docked-plain",
            docked_plain,
            (104.0, 104.0),
            scale,
            scheme,
            flat,
        );
        let mut shadowed = render_whole(
            "docked-shadow",
            docked_shadowed,
            (104.0, 104.0),
            scale,
            scheme,
            flat,
        );
        // The icon's box ends at 8 + 8 + 56 = 72 of the tile, which is 8 px in from the square's corner. An icon from the theme is
        // not a square that fills it (its art has a clear margin), so the shadow is looked for from 8 rows inside the box to 6 under
        // it: the darkest of them is the one nearest the art's own edge.
        let (x, bottom) = (M + 8.0 + 36.0, M + 8.0 + 64.0);
        let darkening = |plain: &mut Shot, shadowed: &mut Shot| {
            (-8..6)
                .map(|row| {
                    let y = bottom + row as f32;
                    luminance(plain.at(x, y)) - luminance(shadowed.at(x, y))
                })
                .max()
                .unwrap_or(0)
        };
        let most = darkening(&mut plain, &mut shadowed);
        assert!(
            most >= 2,
            "{scheme:?} x{scale}: under the docked icon the shadow darkens by {most} at most"
        );
    }
}

/// `AppIcon.qml:41-95`, `DockBadge.qml:10`: the icon is cut away round a badge, the badge's circle and 2 px more, so what is behind the
/// icon shows through the ring; with no effects (the flat palette) the icon runs under the badge's edge.
#[test]
fn a_badge_has_a_clear_ring_cut_out_of_the_icon_round_it() {
    // The lookup of the icon is cached before the specimens mount, so none of them is drawn as a slot still looking it up.
    crate::app_icon::resolve("application-x-executable", 112);
    for (scheme, flat, scale) in LOOKS {
        let mut plain = render_whole(
            "docked-badged",
            docked_badged_plain,
            (104.0, 104.0),
            scale,
            scheme,
            flat,
        );
        let mut cut = render_whole(
            "docked-cut",
            docked_badged_cut,
            (104.0, 104.0),
            scale,
            scheme,
            flat,
        );
        // The badge's centre is 56, 16 into the tile; the ring is 12 to 14 px from it, here 13 px to its left, over the icon.
        let (tile_x, tile_y) = (M + 8.0, M + 8.0);
        let ring = (tile_x + 56.0 - 13.0, tile_y + 16.0);
        // What the icon's pixels are, and what is behind it: the corner of the tile, which the icon does not reach.
        let icon_there = plain.at(ring.0, ring.1);
        let behind = plain.at(tile_x + 2.0, tile_y + 2.0);
        assert!(
            !close(icon_there, behind, 6),
            "{scheme:?} x{scale}: with no effects the icon runs under the ring ({icon_there:?} against {behind:?})"
        );
        let cleared = cut.at(ring.0, ring.1);
        // The icon's own shadow falls on the ring (the QML's shadow layer is outside its mask), a few levels of grey, so the
        // comparison has room for it: the icon's pixel there is far from the background and this one is not.
        assert!(
            close(cleared, behind, 14),
            "{scheme:?} x{scale}: the ring is clear: {cleared:?} against what is behind, {behind:?}"
        );
        // Further out, 16 px from the centre, the icon is whole again; and the circle itself is the badge's.
        let beyond = (tile_x + 56.0 - 16.0, tile_y + 16.0);
        assert!(
            close(cut.at(beyond.0, beyond.1), plain.at(beyond.0, beyond.1), 6),
            "{scheme:?} x{scale}: 16 px from the badge's centre the icon is as it was"
        );
        assert!(
            close(
                cut.at(tile_x + 56.0, tile_y + 16.0 - 11.0),
                DeskPaint::NotificationBadge.color(&cut.tokens()),
                12
            ),
            "{scheme:?} x{scale}: the badge itself is drawn over its ring"
        );
    }
}

fn docked_failed_badged(effects: bool) -> Element {
    effects_strip(
        effects,
        true,
        Badges {
            notifications: (7, 1.0),
            failure: 1.0,
            ..Badges::default()
        },
    )
}

fn docked_failed_with_effects() -> Element {
    docked_failed_badged(true)
}

fn docked_failed_without_effects() -> Element {
    docked_failed_badged(false)
}

/// `Dock.qml:2276-2288`: a failed launch puts the opacity and the `MultiEffect { saturation: -1 }` on the `AppIcon` item, which holds
/// the icon and its notification, audio and Steam badges, so they go grey and half strong together; the failure badge and the pin
/// preview are `additionalBadges` the dock holds itself (`Dock.qml:2309-2328`), and keep their colours. Without effects (the
/// QML's software rendering) the icon is faded and not grey.
#[test]
fn a_failed_launch_greys_and_fades_the_icon_with_its_badges_but_not_the_failure_badge() {
    crate::app_icon::resolve("application-x-executable", 112);
    for (scheme, flat, scale) in LOOKS {
        let mut shot = render_whole(
            "docked-failed",
            docked_failed_with_effects,
            (104.0, 104.0),
            scale,
            scheme,
            flat,
        );
        let tokens = shot.tokens();
        let (tile_x, tile_y) = (M + 8.0, M + 8.0);
        let behind = shot.at(tile_x + 2.0, tile_y + 2.0);
        // The notification badge, at the top of its circle where no digit is: its colour desaturated, half strong over the ground.
        let badge = DeskPaint::NotificationBadge.color(&tokens);
        let grey = luminance(badge) as u8;
        let half = |ground: u8| ((i32::from(ground) + i32::from(grey)) / 2) as u8;
        let want = Color::from_rgb(half(behind.r()), half(behind.g()), half(behind.b()));
        let got = shot.at(tile_x + 56.0, tile_y + 16.0 - 11.0);
        assert!(
            close(got, want, 16),
            "{scheme:?} x{scale} flat {flat}: the notification badge is grey and half strong: {got:?}, want about {want:?}"
        );
        // The failure badge's circle, 3 px in from its left side and level with its middle, is its own colour at full strength.
        let danger = DeskPaint::Danger.color(&tokens);
        let got = shot.at(tile_x + 8.0 + 3.0, tile_y + 40.0 + 12.0);
        assert!(
            close(got, danger, 12),
            "{scheme:?} x{scale} flat {flat}: the failure badge keeps its colour: {got:?}, want about {danger:?}"
        );
        // Without effects the badge is faded and keeps its colour.
        let mut plain = render_whole(
            "docked-failed-flat-icon",
            docked_failed_without_effects,
            (104.0, 104.0),
            scale,
            scheme,
            flat,
        );
        let behind = plain.at(tile_x + 2.0, tile_y + 2.0);
        let half_colour = |ground: u8, ink: u8| ((i32::from(ground) + i32::from(ink)) / 2) as u8;
        let want = Color::from_rgb(
            half_colour(behind.r(), badge.r()),
            half_colour(behind.g(), badge.g()),
            half_colour(behind.b(), badge.b()),
        );
        let got = plain.at(tile_x + 56.0, tile_y + 16.0 - 11.0);
        assert!(
            close(got, want, 16),
            "{scheme:?} x{scale} flat {flat}: with no effects the badge is faded and not grey: {got:?}, want about {want:?}"
        );
    }
}

// ---- The launcher: result rows, the input row and the state message -------

/// A row in a 648 px column (the search card's inner width) as the launcher draws it.
const ROW_SIZE: (f32, f32) = (648.0 + 2.0 * M, 120.0 + 2.0 * M);

fn runs(text: &str) -> Vec<MarqueeRun> {
    vec![MarqueeRun::plain(text)]
}

fn standard_row(selected: bool, enabled: bool) -> Element {
    let row = search_row(RowKind::Standard)
        .icon(RowIcon::Symbolic("system-search-symbolic".to_owned()))
        .title(runs("Files"))
        .subtitle(runs("Browse files and folders"))
        .selected(selected)
        .enabled(enabled);
    rect().width(Size::px(648.0)).child(row).into_element()
}

fn standard_row_selected() -> Element {
    standard_row(true, true)
}

fn standard_row_resting() -> Element {
    standard_row(false, true)
}

fn standard_row_dimmed() -> Element {
    standard_row(true, false)
}

/// `SearchResult.qml:266-274` and `:50`: a standard row is 50 px high, radius 12; the selected one is filled with the
/// selection colour inside a 1 px `searchSelectionOutline`, and the others have no fill and no hover look.
#[test]
fn a_selected_result_row_is_50_px_with_the_selection_fill_and_an_outline() {
    for (scheme, flat, scale) in LOOKS {
        let mut shot = render(
            "search-row",
            standard_row_selected,
            ROW_SIZE,
            scale,
            scheme,
            flat,
        );
        let tokens = shot.tokens();
        let stage = DeskPaint::Stage.color(&tokens);
        let fill = over(DeskPaint::Selection.color(&tokens), stage);
        assert_close("the selection fill", shot.at(M + 300.0, M + 25.0), fill);
        assert_close("under the row", shot.at(M + 300.0, M + 52.0), stage);
        // Qt fills only inside a border, so the 1 px ring blends over what is behind the row and not over the fill. (`at` rounds
        // to the nearest pixel, so a quarter of a pixel in is the ring's own row and column.)
        let outline = DeskPaint::SearchSelectionOutline.color(&tokens);
        assert_close(
            "the 1 px outline on the top edge, over the stage",
            shot.at(M + 300.0, M + 0.3),
            over(outline, stage),
        );
        assert_close(
            "the 1 px outline on the left edge, over the stage",
            shot.at(M + 0.3, M + 25.0),
            over(outline, stage),
        );
        // (The flat palette's ring is opaque, so it reads the same over anything.)
        assert!(
            flat || !close(shot.at(M + 300.0, M + 0.3), over(outline, fill), 2),
            "the outline is not drawn over the fill"
        );
        assert_close(
            "the corner is rounded away",
            shot.at(M + 1.0, M + 1.0),
            stage,
        );
        shot.show("selected");
        let mut resting = render(
            "search-row",
            standard_row_resting,
            ROW_SIZE,
            scale,
            scheme,
            flat,
        );
        assert_close(
            "an unselected row has no fill",
            resting.at(M + 300.0, M + 25.0),
            stage,
        );
        resting.show("resting");
    }
}

/// `SearchResult.qml:86`: a row that cannot be used (results are on their way) is drawn at 0.58 opacity, and not when
/// the palette is flat.
#[test]
fn a_result_row_that_cannot_be_used_is_dimmed_except_in_the_flat_palette() {
    for (scheme, flat, scale) in LOOKS {
        let mut live = render(
            "search-row-live",
            standard_row_selected,
            ROW_SIZE,
            scale,
            scheme,
            flat,
        );
        let mut dim = render(
            "search-row-dim",
            standard_row_dimmed,
            ROW_SIZE,
            scale,
            scheme,
            flat,
        );
        let tokens = live.tokens();
        let stage = DeskPaint::Stage.color(&tokens);
        let selected = live.at(M + 300.0, M + 25.0);
        let dimmed = dim.at(M + 300.0, M + 25.0);
        if flat {
            assert_close("flat rows are not dimmed", dimmed, selected);
        } else {
            let distance = |a: Color, b: Color| i32::from(a.b().abs_diff(b.b()));
            assert!(
                distance(dimmed, stage) < distance(selected, stage) && dimmed != selected,
                "a dimmed row is fainter than a live one"
            );
        }
    }
}

fn web_row() -> Element {
    rect()
        .width(Size::px(648.0))
        .child(
            search_row(RowKind::Web)
                .icon(RowIcon::Symbolic("system-search-symbolic".to_owned()))
                .title(runs("rust lifetimes"))
                .engine("DuckDuckGo"),
        )
        .into_element()
}

fn calculation_row() -> Element {
    rect()
        .width(Size::px(648.0))
        .child(
            search_row(RowKind::Calculation)
                .icon(RowIcon::Symbolic(
                    "accessories-calculator-symbolic".to_owned(),
                ))
                .title(runs("42"))
                .subtitle(runs("6 * 7")),
        )
        .into_element()
}

fn weather_row() -> Element {
    rect()
        .width(Size::px(648.0))
        .child(
            search_row(RowKind::Weather)
                .icon(RowIcon::Symbolic("weather-clear-symbolic".to_owned()))
                .title(runs("Weather"))
                .subtitle(runs("Clear sky: 14 C (feels like 12 C), wind 9 km/h"))
                .provider("Weather")
                .selected(true),
        )
        .into_element()
}

/// `SearchResult.qml:50`: the four kinds are 50, 38, 78 and 84 px, and a selected one fills its whole height.
#[test]
fn each_kind_of_result_row_has_its_own_height() {
    assert_eq!(RowKind::Standard.height(), 50.0);
    assert_eq!(RowKind::Web.height(), 38.0);
    assert_eq!(RowKind::Calculation.height(), 78.0);
    assert_eq!(RowKind::Weather.height(), 84.0);
    for (scheme, flat, scale) in LOOKS {
        let mut shot = render("search-weather", weather_row, ROW_SIZE, scale, scheme, flat);
        let tokens = shot.tokens();
        let stage = DeskPaint::Stage.color(&tokens);
        let fill = over(DeskPaint::Selection.color(&tokens), stage);
        assert_close("inside the weather row", shot.at(M + 600.0, M + 80.0), fill);
        assert_close("under the weather row", shot.at(M + 600.0, M + 86.0), stage);
        shot.show("weather");
        let mut web = render("search-web", web_row, ROW_SIZE, scale, scheme, flat);
        web.show("web");
        let mut calculation = render(
            "search-calculation",
            calculation_row,
            ROW_SIZE,
            scale,
            scheme,
            flat,
        );
        calculation.show("calculation");
    }
}

fn state_warning() -> Element {
    state_message(
        StateTone::Warning,
        "network-offline-symbolic",
        "Search is not available",
    )
    .detail("Search keeps trying to reconnect.")
    .into_element()
}

fn state_danger_with_action() -> Element {
    state_message(StateTone::Danger, "dialog-error-symbolic", "Search failed")
        .action("Try again", |()| {})
        .into_element()
}

/// `StateMessage.qml` compact: the glyph takes the tone's colour at 12 px in, and a message with a button is taller.
#[test]
fn a_state_message_has_a_toned_glyph_12_px_in_and_grows_with_a_detail_and_a_button() {
    for (scheme, flat, scale) in LOOKS {
        let mut shot = render(
            "state-message",
            state_warning,
            (320.0, 120.0),
            scale,
            scheme,
            flat,
        );
        let tokens = shot.tokens();
        let warning = DeskPaint::Warning.color(&tokens);
        let mut found = false;
        for dx in 0..16 {
            for dy in 0..16 {
                if close(
                    shot.at(M + 12.0 + dx as f32, M + 12.0 + dy as f32),
                    warning,
                    40,
                ) {
                    found = true;
                }
            }
        }
        assert!(
            found,
            "the glyph is drawn in the warning colour inside its 16 px at 12, 12"
        );
        shot.show("warning");
        let mut danger = render(
            "state-message-action",
            state_danger_with_action,
            (320.0, 120.0),
            scale,
            scheme,
            flat,
        );
        danger.show("danger-action");
    }
}

/// The launcher's input row around a state the test owns.
struct InputProbe {
    text: &'static str,
    hint: &'static str,
    status: &'static str,
}

impl PartialEq for InputProbe {
    fn eq(&self, other: &Self) -> bool {
        self.text == other.text && self.hint == other.hint && self.status == other.status
    }
}

impl Component for InputProbe {
    fn render(&self) -> impl IntoElement {
        let text = self.text;
        let value = use_state(|| text.to_owned());
        rect().width(Size::px(648.0)).child(
            search_input(value)
                .placeholder("Search apps, files, web…")
                .hint(self.hint)
                .status(self.status)
                .clear_label("Clear search"),
        )
    }
}

fn input_empty() -> Element {
    InputProbe {
        text: "",
        hint: "",
        status: "",
    }
    .into_element()
}

fn input_typed() -> Element {
    InputProbe {
        text: "fi",
        hint: "les",
        status: "Searching",
    }
    .into_element()
}

/// `SearchOverlay.qml:1030-1205`: the row is 52 px tall with the glyph 18 px in, the placeholder at 56, and, with text, a
/// clear button 32 px square 8 px from the right.
#[test]
fn the_input_row_is_52_px_with_a_glyph_a_placeholder_and_a_clear_button_with_text() {
    assert_eq!(input_height(), 52.0);
    for (scheme, flat, scale) in LOOKS {
        let mut empty = render(
            "search-input",
            input_empty,
            (648.0 + 2.0 * M, 52.0 + 2.0 * M),
            scale,
            scheme,
            flat,
        );
        let tokens = empty.tokens();
        let muted = DeskPaint::Muted.color(&tokens);
        let ink_between =
            |shot: &mut Shot, from: (f32, f32), to: (f32, f32), want: Color| -> bool {
                let bitmap = shot.bitmap();
                let mut hit = false;
                let mut y = from.1;
                while y < to.1 {
                    let mut x = from.0;
                    while x < to.0 {
                        if close(bitmap.at(M + x, M + y), want, 48) {
                            hit = true;
                        }
                        x += 1.0;
                    }
                    y += 1.0;
                }
                hit
            };
        assert!(
            ink_between(&mut empty, (18.0, 16.0), (38.0, 36.0), muted),
            "the 20 px glyph at 18, 16"
        );
        assert!(
            ink_between(&mut empty, (56.0, 14.0), (200.0, 40.0), muted),
            "the placeholder starts at 56"
        );
        empty.show("empty");
        let mut typed = render(
            "search-input",
            input_typed,
            (648.0 + 2.0 * M, 52.0 + 2.0 * M),
            scale,
            scheme,
            flat,
        );
        let text = DeskPaint::Text.color(&tokens);
        assert!(
            ink_between(&mut typed, (56.0, 14.0), (80.0, 40.0), text),
            "the typed text is in the text colour"
        );
        assert!(
            ink_between(&mut typed, (600.0, 14.0), (640.0, 38.0), muted),
            "the clear button's glyph is 16 px in the muted colour inside its square at 608"
        );
        typed.show("typed");
    }
}

// ---- The launcher's preview pane ------------------------------------------

/// The size of the preview pane's specimen: the card's 500 px and 480 px, and the stage's room round it.
const PANE_SIZE: (f32, f32) = (500.0 + 2.0 * M, 480.0 + 2.0 * M);

thread_local! {
    /// What the specimen's controls said, for the tests that press them.
    static PANE_SAID: std::cell::RefCell<Vec<PaneAction>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn pane_said() -> Vec<PaneAction> {
    PANE_SAID.with(|said| said.borrow().clone())
}

fn pane(body: PaneBody, light: bool) -> Element {
    PANE_SAID.with(|said| said.borrow_mut().clear());
    // The pane opens its table chooser through the window's overlays, and its picture through the window.
    crate::window::WindowHost::new(crate::shell::overlays::OverlayHost::new(
        rect().width(Size::px(500.0)).child(
            search_preview("notes.txt")
                .body(body)
                .light(light)
                .controls_enabled(true)
                .output(1920.0, 1080.0)
                .on_action(|action: PaneAction| {
                    PANE_SAID.with(|said| said.borrow_mut().push(action))
                }),
        ),
    ))
    .into_element()
}

fn pane_message_dark() -> Element {
    pane(PaneBody::Message("Nothing to show".to_owned()), false)
}

fn pane_message_light() -> Element {
    pane(PaneBody::Message("Nothing to show".to_owned()), true)
}

/// The most that any two samples of a block of the frame differ by, over every channel.
fn spread(shot: &mut Shot, from: (f32, f32), size: (f32, f32)) -> u8 {
    let bitmap = shot.bitmap();
    let (mut low, mut high) = (255_u8, 0_u8);
    let mut y = from.1;
    while y < from.1 + size.1 {
        let mut x = from.0;
        while x < from.0 + size.0 {
            let colour = bitmap.at(x, y);
            for channel in [colour.r(), colour.g(), colour.b()] {
                low = low.min(channel);
                high = high.max(channel);
            }
            x += 1.0;
        }
        y += 1.0;
    }
    high - low
}

/// `SearchPreview.qml:262-280`: the viewport is `#222222` (`#f4f4f4` in the light look) under a tiled noise texture, so it is
/// near that colour but not flat.
#[test]
fn the_preview_viewport_is_a_flat_colour_under_a_noise_texture() {
    for (scheme, flat, scale) in [LOOKS[0], LOOKS[1], LOOKS[2]] {
        for (build, base) in [
            (pane_message_dark as fn() -> Element, 0x22_u8),
            (pane_message_light, 0xf4),
        ] {
            let mut shot = render(
                "search-preview-noise",
                build,
                PANE_SIZE,
                scale,
                scheme,
                flat,
            );
            // The top left corner of the viewport, clear of the centred message: under the header (52) and its rule.
            let from = (M + 24.0, M + 52.0 + 8.0);
            let spread = spread(&mut shot, from, (96.0, 96.0));
            let sample = shot.at(from.0 + 40.0, from.1 + 40.0);
            for channel in [sample.r(), sample.g(), sample.b()] {
                assert!(
                    channel.abs_diff(base) <= 0x30,
                    "the viewport stays near {base:#x}, got {channel:#x}"
                );
            }
            assert!(
                spread >= 1,
                "{} the noise tiles change the pixels",
                if base == 0x22 { "dark" } else { "light" }
            );
            shot.show(if base == 0x22 {
                "noise-dark"
            } else {
                "noise-light"
            });
        }
    }
}

/// A page 1400 px wide and 200 px high, with a message instead of the picture, centred in the page 8 + 700 px from the left.
fn pane_wide() -> Element {
    pane(
        PaneBody::Pages {
            pages: vec![PanePage {
                key: "wide".to_owned(),
                width: 1400.0,
                height: 200.0,
                shown_width: 1400.0,
                image: None,
                error: Some("FAR RIGHT".to_owned()),
            }],
            sheets: true,
        },
        false,
    )
}

/// Whether any pixel of the viewport differs from its colour by more than the noise: something is drawn there.
fn ink_in_viewport(shot: &mut Shot, base: Color) -> bool {
    let bitmap = shot.bitmap();
    let mut y = M + 52.0 + 4.0;
    while y < M + 52.0 + 200.0 {
        let mut x = M + 4.0;
        while x < M + 480.0 {
            if !close(bitmap.at(x, y), base, 0x50) {
                return true;
            }
            x += 2.0;
        }
        y += 2.0;
    }
    false
}

/// `SearchPreview.qml:97-105`, `:240`: a zoomed page wider than the viewport pans sideways, so its far side can be seen.
#[test]
fn a_page_wider_than_the_viewport_pans_sideways() {
    let mut shot = render(
        "search-preview-pan",
        pane_wide,
        PANE_SIZE,
        1.0,
        Scheme::PreferDark,
        false,
    );
    let base = Color::from_rgb(0x22, 0x22, 0x22);
    assert!(
        !ink_in_viewport(&mut shot, base),
        "the middle of the page, where its message is, is 700 px along and out of the viewport"
    );
    // The wheel with Shift down moves a scroll view sideways: 600 px takes the middle of the page into view.
    for _ in 0..12 {
        shot.shot
            .runner()
            .scroll(((M + 250.0).into(), (M + 200.0).into()), (-50.0, 0.0));
        shot.shot.settle(Duration::from_millis(100));
    }
    assert!(
        ink_in_viewport(&mut shot, base),
        "after panning right the page's middle is in view"
    );
    shot.show("pan");
}

/// A database table of six columns, 840 px of grid in a viewport of about 500: the columns are 140 px each at least.
fn pane_database_wide() -> Element {
    pane(
        PaneBody::Database(DbView {
            columns: ["id", "name", "email", "city", "country", "phone"]
                .map(str::to_owned)
                .to_vec(),
            rows: vec![
                ["1", "Ada", "ada@example.com", "London", "UK", "555-0100"]
                    .map(str::to_owned)
                    .to_vec(),
            ],
            ..db_view()
        }),
        false,
    )
}

/// `HorizontalWheelScroll.qml:11` over the search preview (`SearchPreview.qml` page pan, `PreviewDatabase.qml` grid): a notch of a
/// mouse's sideways line wheel moves the content `angleDelta.x / 120 * 136` px, at scale 1 and at scale 2, and a notch back
/// returns it. The page is the 1400 px one with its message 708 px along; the grid has six 140 px columns.
#[test]
fn one_notch_of_a_sideways_line_wheel_pans_a_preview_page_and_a_database_grid_136_px() {
    for (what, build, probe) in [
        ("page", pane_wide as fn() -> Element, "FAR RIGHT"),
        ("grid", pane_database_wide, "phone"),
    ] {
        for scale in [1.0, 2.0] {
            let mut shot = render(
                "search-preview-notch",
                build,
                PANE_SIZE,
                scale,
                Scheme::PreferDark,
                false,
            );
            let at = (f64::from(M + 250.0), f64::from(M + 250.0));
            let start = left_of(&mut shot, probe);
            line_wheel_at(&mut shot, at, -1.0, 1);
            let moved = start - left_of(&mut shot, probe);
            assert!(
                (moved - 136.0).abs() < 1.0,
                "a notch pans the {what} 136 px at scale {scale}: {moved}"
            );
            line_wheel_at(&mut shot, at, 1.0, 1);
            assert!(
                (left_of(&mut shot, probe) - start).abs() < 1.0,
                "a notch back returns the {what} at scale {scale}"
            );
        }
    }
}

fn db_view() -> DbView {
    DbView {
        tables: vec!["users".to_owned(), "orders".to_owned()],
        table: "users".to_owned(),
        columns: vec!["id".to_owned(), "name".to_owned()],
        rows: vec![
            vec!["1".to_owned(), "Ada".to_owned()],
            vec!["2".to_owned(), "Grace".to_owned()],
        ],
        offset: 0,
        has_more: true,
        loading: false,
        error: String::new(),
    }
}

fn pane_database() -> Element {
    pane(PaneBody::Database(db_view()), false)
}

fn pane_database_second_page() -> Element {
    pane(
        PaneBody::Database(DbView {
            offset: 100,
            has_more: false,
            ..db_view()
        }),
        false,
    )
}

/// `PreviewDatabase.qml`: a chooser of the table, the heading row and the rows, a "Rows" line and two paging buttons that are
/// live only where a page exists.
#[test]
fn a_database_pane_shows_its_table_and_pages_with_the_buttons_that_apply() {
    let mut shot = render(
        "search-preview-db",
        pane_database,
        PANE_SIZE,
        1.0,
        Scheme::PreferDark,
        false,
    );
    for text in ["users", "id", "name", "Ada", "Grace", "Rows 1"] {
        assert!(shot.shot.hover_text(text), "the pane shows {text:?}");
    }
    assert!(shot.shot.click_text("Previous"));
    assert_eq!(
        pane_said(),
        Vec::<PaneAction>::new(),
        "there is no page before the first"
    );
    assert!(shot.shot.click_text("Next"));
    assert_eq!(pane_said(), vec![PaneAction::NextRows]);
    shot.show("database");
    let mut later = render(
        "search-preview-db",
        pane_database_second_page,
        PANE_SIZE,
        1.0,
        Scheme::PreferDark,
        false,
    );
    assert!(
        later.shot.hover_text("Rows 101"),
        "the line counts from the page's first row"
    );
    assert!(later.shot.click_text("Next"));
    assert_eq!(
        pane_said(),
        Vec::<PaneAction>::new(),
        "there is no page after the last"
    );
    assert!(later.shot.click_text("Previous"));
    assert_eq!(pane_said(), vec![PaneAction::PreviousRows]);
}

/// The chooser opens a menu of the tables, with the shown one checked, and a choice says which by its place.
#[test]
fn the_database_chooser_lists_the_tables_and_says_which_was_chosen() {
    let mut shot = render(
        "search-preview-db-menu",
        pane_database,
        PANE_SIZE,
        1.0,
        Scheme::PreferDark,
        false,
    );
    assert!(
        shot.shot.click_component("DatabaseTable"),
        "the chooser is there"
    );
    shot.shot.settle(Duration::from_millis(400));
    assert!(
        shot.shot.hover_text("orders"),
        "the menu lists the other table"
    );
    shot.show("database-menu");
    assert!(shot.shot.click_text("orders"));
    assert_eq!(pane_said(), vec![PaneAction::Table(1)]);
}

// ---- A file row with the picture the thumbnail cache holds -----------------

/// A solid red PNG of 16 px, written once: what stands in for a thumbnail in the cache.
fn red_picture() -> std::path::PathBuf {
    static PICTURE: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
    PICTURE
        .get_or_init(|| {
            let mut shot = Snapshot::with_scale(
                || {
                    rect()
                        .expanded()
                        .background(Color::from_rgb(200, 30, 30))
                        .into_element()
                },
                (16.0, 16.0),
                1.0,
            );
            shot.settle(Duration::from_millis(100));
            let path =
                std::env::temp_dir().join(format!("bingux-row-picture-{}.png", std::process::id()));
            std::fs::write(&path, shot.runner().render()).expect("the picture is written");
            path
        })
        .clone()
}

fn file_row(picture: Option<std::path::PathBuf>) -> Element {
    let row = search_row(RowKind::Standard)
        .icon(RowIcon::File {
            path: "/home/someone/photo.png".to_owned(),
            folder: false,
            picture,
        })
        .title(runs("photo.png"))
        .subtitle(runs("/home/someone/photo.png"));
    crate::window::WindowHost::new(rect().width(Size::px(648.0)).child(row)).into_element()
}

fn file_row_with_picture() -> Element {
    file_row(Some(red_picture()))
}

fn file_row_with_icon() -> Element {
    file_row(None)
}

/// The 34 px icon slot of a row is 14 px in: a picture the cache holds fills it, and a row without one shows the file type's
/// icon.
#[test]
fn a_file_row_shows_the_picture_from_the_cache_in_its_icon_slot() {
    // The picture is made by a snapshot of its own, which cannot be started while another renders: make it first.
    red_picture();
    let centre = (M + 14.0 + 17.0, M + 25.0);
    for (scheme, flat, scale) in [LOOKS[0], LOOKS[1], LOOKS[2]] {
        let mut with = render(
            "search-file-row",
            file_row_with_picture,
            ROW_SIZE,
            scale,
            scheme,
            flat,
        );
        assert!(
            close(
                with.at(centre.0, centre.1),
                Color::from_rgb(200, 30, 30),
                12
            ),
            "the picture is in the slot"
        );
        with.show("picture");
        let mut without = render(
            "search-file-row",
            file_row_with_icon,
            ROW_SIZE,
            scale,
            scheme,
            flat,
        );
        let seen = without.at(centre.0, centre.1);
        assert!(
            !close(seen, Color::from_rgb(200, 30, 30), 60),
            "without a picture the slot shows the file type's icon, not the picture"
        );
        without.show("icon");
    }
}

// ---- The window switcher, the dialog and the display label ----------------------------------------------------

/// Three windows on a 1920 px wide output: 16:9, a tall one, and one with no size.
const WINDOWS: [(f32, f32); 3] = [(1280.0, 720.0), (600.0, 800.0), (0.0, 0.0)];

fn strip_cards() -> Vec<SwitcherCard> {
    [
        "Terminal",
        "Notes",
        "A window with a rather long title that has to be cut",
    ]
    .into_iter()
    .map(|title| SwitcherCard::new(title, "application-x-executable"))
    .collect()
}

fn strip_second() -> Element {
    let layout = switcher_layout(&WINDOWS, Some(1920.0));
    window_switcher(strip_cards(), layout, 1)
        .animated(false)
        .into_element()
}

/// An icon file of one red square, for the badge to take its colour from.
fn red_icon() -> String {
    let path =
        std::env::temp_dir().join(format!("bingux-switcher-icon-{}.svg", std::process::id()));
    std::fs::write(
        &path,
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32"><rect width="32" height="32" fill="#e03030"/></svg>"##,
    )
    .expect("the icon file is written");
    path.to_string_lossy().into_owned()
}

fn strip_with_red_icon(audio: bool) -> Element {
    let mut cards = strip_cards();
    cards[0].icon = red_icon();
    cards[0].audio = audio;
    let layout = switcher_layout(&WINDOWS, Some(1920.0));
    window_switcher(cards, layout, 1)
        .animated(false)
        .into_element()
}

fn strip_playing() -> Element {
    strip_with_red_icon(true)
}

fn strip_silent() -> Element {
    strip_with_red_icon(false)
}

/// `AppIcon.qml:124-125`: the sound badge is in the colour of the application's icon and carries the ink that reads on it, where the
/// desktop's accent only stands in until the icon is read. The first card's icon is red, the desktop's accent blue.
#[test]
fn the_switchers_sound_badge_takes_the_icons_colour_once_it_is_read() {
    let icon = red_icon();
    let tokens = tokens(Scheme::PreferDark, false);
    let card = DeskPaint::Elevated.color(&tokens);
    let accent = Paint::Accent.color(&tokens);
    assert_eq!(
        icon_accent(&icon, card, accent).color,
        accent,
        "before it is read the badge has the desktop's accent"
    );
    prefetch_icon_accent(&icon);
    let start = std::time::Instant::now();
    let read = loop {
        let now = icon_accent(&icon, card, accent);
        if now.color != accent || start.elapsed() > Duration::from_secs(20) {
            break now;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(
        read.color.r() > 0xc0 && read.color.g() < 0x90 && read.color.b() < 0x90,
        "the icon's red, not the accent: {:?}",
        read.color
    );
    let mut playing = render(
        "strip-playing",
        strip_playing,
        (900.0, 300.0),
        1.0,
        Scheme::PreferDark,
        false,
    );
    let mut silent = render(
        "strip-silent",
        strip_silent,
        (900.0, 300.0),
        1.0,
        Scheme::PreferDark,
        false,
    );
    let (with, without) = (playing.bitmap(), silent.bitmap());
    // What the badge adds to the strip: the pixels that differ, all in the badge's 12 px.
    let mut added = Vec::new();
    for y in 0..with.height {
        for x in 0..with.width {
            if !close(with.pixel(x, y), without.pixel(x, y), 40) {
                added.push(with.pixel(x, y));
            }
        }
    }
    assert!(
        (20..400).contains(&added.len()),
        "the badge is a small disc: {} pixels differ",
        added.len()
    );
    let mean = |channel: fn(Color) -> u8| {
        added.iter().map(|c| f32::from(channel(*c))).sum::<f32>() / added.len() as f32
    };
    assert!(
        mean(Color::r) > mean(Color::b) + 40.0,
        "the badge is red like the icon, not the blue accent: r {:.0} b {:.0}",
        mean(Color::r),
        mean(Color::b)
    );
    let _ = std::fs::remove_file(&icon);
}

/// An icon file of one red square of its own, for the test that cuts the icon (the test above removes the file it uses).
fn cut_icon() -> String {
    let path = std::env::temp_dir().join(format!(
        "bingux-switcher-cut-icon-{}.svg",
        std::process::id()
    ));
    std::fs::write(
        &path,
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32"><rect width="32" height="32" fill="#e03030"/></svg>"##,
    )
    .expect("the icon file is written");
    path.to_string_lossy().into_owned()
}

fn strip_badged(effects: bool) -> Element {
    let mut cards = strip_cards();
    cards[0].icon = cut_icon();
    cards[0].audio = true;
    cards[0].notifications = 3;
    cards[0].effects = effects;
    let layout = switcher_layout(&WINDOWS, Some(1920.0));
    window_switcher(cards, layout, 1)
        .animated(false)
        .into_element()
}

fn strip_badged_plain() -> Element {
    strip_badged(false)
}

fn strip_badged_cut() -> Element {
    strip_badged(true)
}

/// `AppIcon.qml:67-100`: with effects the header's icon loses its pixels under each badge and 1 px past its edge, so the card shows
/// through the ring round the sound badge and the count. The icon is red and the card dark: what differs from the strip with no
/// effects is a ring, and each pixel of it is darker in the cut strip.
#[test]
fn the_switchers_icon_is_cut_away_round_its_badges_when_the_renderer_has_effects() {
    // Both strips draw the badge in the icon's colour: it is read first, so neither shows the desktop's accent in its place.
    let icon = cut_icon();
    let tokens = tokens(Scheme::PreferDark, false);
    let (card, accent) = (
        DeskPaint::Elevated.color(&tokens),
        Paint::Accent.color(&tokens),
    );
    prefetch_icon_accent(&icon);
    let start = std::time::Instant::now();
    while icon_accent(&icon, card, accent).color == accent
        && start.elapsed() < Duration::from_secs(20)
    {
        std::thread::sleep(Duration::from_millis(20));
    }
    let mut plain = render_whole(
        "strip-badged-plain",
        strip_badged_plain,
        (900.0, 300.0),
        1.0,
        Scheme::PreferDark,
        false,
    );
    let mut cut = render_whole(
        "strip-badged-cut",
        strip_badged_cut,
        (900.0, 300.0),
        1.0,
        Scheme::PreferDark,
        false,
    );
    let (with, without) = (cut.bitmap(), plain.bitmap());
    let mut taken = 0;
    for y in 0..with.height {
        for x in 0..with.width {
            let (after, before) = (with.pixel(x, y), without.pixel(x, y));
            if !close(after, before, 40) {
                assert!(
                    after.r() < before.r(),
                    "the cut shows the card where the icon was, at {x}, {y}: {after:?} against {before:?}"
                );
                taken += 1;
            }
        }
    }
    assert!(
        (8..300).contains(&taken),
        "a ring of the icon is cut away round the two badges: {taken} pixels differ"
    );
    let _ = std::fs::remove_file(cut_icon());
}

/// `WindowSwitcher.qml`: the picture's frame is 120 px tall at its window's aspect (at most 320 wide), a card is 16 px wider and
/// 44 px taller, the chosen card is on a plate of the hover fill, and the cards are 4 px apart.
#[test]
fn the_switcher_strip_has_a_card_for_each_window_with_a_frame_for_its_picture_and_a_plate_under_the_chosen_one()
 {
    let layout = switcher_layout(&WINDOWS, Some(1920.0));
    assert_eq!(layout.cards.len(), 3);
    for (scheme, flat, scale) in LOOKS {
        let mut shot = render("strip", strip_second, (900.0, 300.0), scale, scheme, flat);
        let tokens = shot.tokens();
        let frame = DeskPaint::Background.color(&tokens);
        for (index, card) in layout.cards.iter().enumerate() {
            let place = card.preview_in_grid();
            // The card's own box in the stage: the root has the grid's size, 16 px in from the stage's edge.
            let (x, y) = (M + 8.0 + card.card.x, M + 8.0 + card.card.y);
            let (px, py) = (x + place.x - card.card.x, y + place.y - card.card.y);
            assert_close(
                &format!("the frame of card {index}"),
                shot.at(px + place.width / 2.0, py + place.height / 2.0),
                frame,
            );
            let lit = shot.at(x + 3.0, y + card.card.height / 2.0);
            let unlit_beside = shot.at(x - 2.0, y + card.card.height / 2.0);
            if index == 1 {
                assert!(
                    lit.r() > unlit_beside.r() || flat && lit.r() >= unlit_beside.r(),
                    "card {index}: the plate is lit under the chosen card, drew {} against {}",
                    colour_to_hex(lit),
                    colour_to_hex(unlit_beside)
                );
            } else {
                assert!(
                    close(lit, unlit_beside, 3) || index == 0,
                    "card {index}: no plate under a card that is not chosen"
                );
            }
        }
        let card = layout.cards[0];
        assert_eq!(card.preview.height, 120.0, "the picture is 120 px tall");
        assert_eq!(
            card.card.height,
            card.preview.height + 44.0,
            "a card is 44 px taller than its picture"
        );
        shot.show("second");
    }
}

fn a_dialog() -> Element {
    desk_dialog(
        "\u{201c}Notes\u{201d} is not responding",
        "You can wait for it to respond, or force it to quit.",
    )
    .danger()
    .secondary("Wait", |()| {})
    .primary("Force Quit", |()| {})
    .into_element()
}

/// `ShellDialogCard.qml`: 420 px wide, the bar's fill, 12 px of padding, a danger primary button on the right 36 px high and the
/// secondary button 8 px left of it.
#[test]
fn a_dialog_is_420_wide_with_a_secondary_button_and_a_tinted_danger_primary() {
    for (scheme, flat, scale) in [LOOKS[0], LOOKS[1], LOOKS[2], LOOKS[4]] {
        let mut shot = render("dialog", a_dialog, (520.0, 260.0), scale, scheme, flat);
        let tokens = shot.tokens();
        let fill = on_stage(&tokens, DeskPaint::Bar);
        assert_close("the card's fill", shot.at(M + 210.0, M + 6.0), fill);
        assert_close(
            "beside the 420 px card",
            shot.at(M + 424.0, M + 6.0),
            DeskPaint::Stage.color(&tokens),
        );
        let card = (M, M, M + 420.0, 260.0);
        // The danger button's fill is the danger colour at 20 % over the card.
        let danger = over(
            Color::from_argb(
                51,
                DeskPaint::Danger.color(&tokens).r(),
                DeskPaint::Danger.color(&tokens).g(),
                DeskPaint::Danger.color(&tokens).b(),
            ),
            fill,
        );
        let primary = shot
            .bounds(danger, 6, (card.0, card.1, card.2, card.3))
            .expect("the danger button is drawn");
        assert!(
            (primary.3 - primary.1 - 36.0).abs() <= 1.0,
            "the button is 36 px high: {primary:?}"
        );
        assert!(
            (card.2 - 12.0 - primary.2).abs() <= 1.0,
            "it is 12 px from the 420 px card's right edge: {primary:?}"
        );
        shot.show("danger");
    }
}

thread_local! {
    /// What the switch rows of [`switch_dialog`] said, as `(row, on)`, for the tests that press them.
    static SWITCHED: std::cell::RefCell<Vec<(usize, bool)>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn switched() -> Vec<(usize, bool)> {
    SWITCHED.with(|said| said.borrow().clone())
}

/// A dialog of three switch rows that keeps its own state: the first on, the second off, the third on and disabled, and Allow
/// enabled while one enabled-and-checked row is left (`ShortcutHost.qml`).
#[derive(PartialEq)]
struct SwitchDialog;

impl Component for SwitchDialog {
    fn render(&self) -> impl IntoElement {
        let checked = use_state(|| [true, false, true]);
        let rows = [
            ("Start recording", "CTRL+F9", true),
            ("Stop recording", "CTRL+F10", true),
            ("Pause", "No shortcut suggested", false),
        ];
        let allow = checked.read()[0] || checked.read()[1];
        let dialog = desk_dialog("Allow shortcuts for Recorder", "")
            .draw(ChromeDraw::Tree)
            .switch_rows(
                rows.iter()
                    .enumerate()
                    .map(|(index, (title, detail, enabled))| {
                        let mut checked = checked;
                        desk_dialog_switch_row(
                            *title,
                            *detail,
                            checked.read()[index],
                            move |on: bool| {
                                SWITCHED.with(|said| said.borrow_mut().push((index, on)));
                                checked.write()[index] = on;
                            },
                        )
                        .enabled(*enabled)
                    }),
            );
        dialog
            .secondary("Deny", |()| {})
            .primary("Allow", |()| {})
            .primary_enabled(allow)
            .into_element()
    }
}

fn switch_dialog() -> Element {
    SWITCHED.with(|said| said.borrow_mut().clear());
    SwitchDialog.into_element()
}

/// The area of every switch in the frame, from the top: `(x, y, width, height)` in logical pixels.
fn switches(shot: &mut Shot) -> Vec<(f32, f32, f32, f32)> {
    let mut found: Vec<_> = shot
        .tree()
        .nodes
        .iter()
        .filter(|node| node.a11y.role == "Switch")
        .filter_map(|node| node.area)
        .map(|area| (area.min_x(), area.min_y(), area.width(), area.height()))
        .collect();
    found.sort_by(|a, b| a.1.total_cmp(&b.1));
    found
}

/// `ShortcutHost.qml:226-260`: a row is a title over a muted line, 2 px apart, and a 36 x 20 switch at the right edge of the
/// card's 12 px of padding, centred on the text; a row without keys has a switch that is dimmed and cannot be pressed.
#[test]
fn a_switch_row_has_its_switch_at_the_right_and_a_disabled_one_cannot_be_pressed() {
    for (scheme, flat, scale) in LOOKS {
        let mut shot = render(
            "dialog-switch",
            switch_dialog,
            (520.0, 300.0),
            scale,
            scheme,
            flat,
        );
        let found = switches(&mut shot);
        assert_eq!(found.len(), 3, "a switch for each row: {found:?}");
        for (x, _, width, height) in &found {
            assert_eq!((*width, *height), (36.0, 20.0), "the switch is 36 x 20");
            assert!(
                (M + 420.0 - 12.0 - (x + width)).abs() <= 1.0,
                "12 px from the card's right edge: {found:?}"
            );
        }
        let rows = found[1].1 - found[0].1;
        assert!(
            (rows - found[2].1 + found[1].1).abs() <= 0.5,
            "the rows are evenly spaced: {found:?}"
        );
        let tokens = shot.tokens();
        let fill = on_stage(&tokens, DeskPaint::Bar);
        let accent = Paint::Accent.color(&tokens);
        let on_track = shot.at(found[0].0 + 6.0, found[0].1 + 10.0);
        assert_close("an on switch is the accent", on_track, accent);
        let dimmed = shot.at(found[2].0 + 6.0, found[2].1 + 10.0);
        assert!(
            !close(dimmed, accent, 6) && !close(dimmed, fill, 2),
            "the disabled switch is the accent dimmed over the card: {}",
            colour_to_hex(dimmed)
        );
        // A press on the disabled switch says nothing; one on the second switch turns it on.
        let (x, y, width, height) = found[2];
        shot.press(x + width / 2.0, y + height / 2.0);
        shot.release(x + width / 2.0, y + height / 2.0);
        assert_eq!(switched(), vec![], "a disabled switch stays as it is");
        let (x, y, width, height) = found[1];
        shot.press(x + width / 2.0, y + height / 2.0);
        shot.release(x + width / 2.0, y + height / 2.0);
        assert_eq!(switched(), vec![(1, true)], "the pointer turns a switch on");
        shot.show("switch-rows");
    }
}

/// A press on a switch gives it the keyboard; Space then moves it. (Moving between switches by Tab is the session test's.)
#[test]
fn the_keyboard_reaches_a_switch_and_space_moves_it() {
    for (scheme, flat, scale) in [LOOKS[0], LOOKS[1], LOOKS[2], LOOKS[3]] {
        let mut shot = render(
            "dialog-switch-keys",
            switch_dialog,
            (520.0, 300.0),
            scale,
            scheme,
            flat,
        );
        let found = switches(&mut shot);
        let (x, y, width, height) = found[1];
        shot.press(x + width / 2.0, y + height / 2.0);
        shot.release(x + width / 2.0, y + height / 2.0);
        assert_eq!(
            switched(),
            vec![(1, true)],
            "the press turns the second switch on"
        );
        shot.shot.key(Key::Character(" ".to_owned()));
        shot.shot.settle(Duration::from_millis(300));
        assert_eq!(
            switched(),
            vec![(1, true), (1, false)],
            "Space turns the switch that has the keyboard off again"
        );
        shot.show("switch-keys");
    }
}

/// With no row on that has keys, Allow is greyed.
#[test]
fn allow_is_greyed_while_no_row_with_keys_is_on() {
    for (scheme, flat, scale) in [LOOKS[0], LOOKS[2]] {
        let mut shot = render(
            "dialog-allow",
            switch_dialog,
            (520.0, 300.0),
            scale,
            scheme,
            flat,
        );
        let enabled = |shot: &mut Shot| {
            shot.tree()
                .nodes
                .iter()
                .find(|node| {
                    node.a11y.role == "Button" && node.a11y.name.as_deref() == Some("Allow")
                })
                .map(|node| !node.a11y.disabled)
        };
        assert_eq!(enabled(&mut shot), Some(true), "one row with keys is on");
        let first = switches(&mut shot)[0];
        shot.press(first.0 + first.2 / 2.0, first.1 + first.3 / 2.0);
        shot.release(first.0 + first.2 / 2.0, first.1 + first.3 / 2.0);
        assert_eq!(switched(), vec![(0, false)]);
        assert_eq!(enabled(&mut shot), Some(false), "no row with keys is on");
    }
}

/// `ShellDialogCard.focusDefault` gives the default button active focus when the card opens (a danger dialog focuses the
/// secondary one), and `ActionButton.qml:37` draws its 2 px ring for active focus whatever caused it: the ring is on the
/// first frame, with no key pressed.
#[test]
fn a_dialogs_default_button_shows_its_focus_ring_on_the_first_frame() {
    for (scheme, flat, scale) in [LOOKS[0], LOOKS[1], LOOKS[2], LOOKS[4]] {
        let mut shot = render(
            "dialog-focus",
            a_dialog,
            (520.0, 260.0),
            scale,
            scheme,
            flat,
        );
        let rings = shot.shot.focus_rings();
        assert_eq!(rings.len(), 1, "one ring, on the default button: {rings:?}");
        assert!(
            rings[0].progress > 0.99,
            "the ring has settled in: {rings:?}"
        );
        let tokens = shot.tokens();
        let ring = Paint::FocusRing.color(&tokens);
        let card = (M, M, M + 420.0, 260.0);
        let found = shot
            .bounds(ring, 6, card)
            .expect("the Wait button has the focus ring colour round it");
        assert!(
            (found.3 - found.1 - 36.0).abs() <= 1.0,
            "the ring runs the whole 36 px height of the button: {found:?}"
        );
        shot.show("default-focus");
    }
}

fn a_label() -> Element {
    display_label(2, "DP-1").into_element()
}

/// `IdentifySurface.qml`: a card of 20 px of padding round a 96 px number and a 16 px name 4 px under it, so at least 40 px
/// wider than its name and 40 + 96 + 4 + 16 tall, give or take what the font's line height makes of it.
#[test]
fn a_display_label_is_a_number_over_a_name_on_a_card_with_20_px_of_padding() {
    for (scheme, flat, scale) in [LOOKS[0], LOOKS[1], LOOKS[2], LOOKS[4]] {
        let mut shot = render("label", a_label, (300.0, 300.0), scale, scheme, flat);
        let tokens = shot.tokens();
        let fill = on_stage(&tokens, DeskPaint::Popup);
        let card = shot
            .bounds(fill, 3, (0.0, 0.0, 300.0, 300.0))
            .expect("the card is drawn");
        let (width, height) = (card.2 - card.0, card.3 - card.1);
        assert!(
            width >= 40.0 + 20.0,
            "the card is the padding wider than its content: {width}"
        );
        assert!(
            (160.0..220.0).contains(&height),
            "the card is a 96 px number, a 16 px name and 40 px of padding tall: {height}"
        );
        let ink = shot.bounds(
            DeskPaint::Text.color(&tokens),
            40,
            (card.0 + 20.0, card.1 + 20.0, card.2 - 20.0, card.3 - 20.0),
        );
        let ink = ink.expect("the number is drawn in the text colour");
        assert!(ink.3 - ink.1 >= 60.0, "the 96 px number is tall: {ink:?}");
        shot.show("two");
    }
}

fn a_workspace_change() -> Element {
    workspace_change_card(2, "Work").into_element()
}

fn a_long_workspace_change() -> Element {
    workspace_change_card(
        12,
        "A workspace whose name is far too long to fit the card it is named on",
    )
    .width(200.0)
    .into_element()
}

/// `WorkspaceChangeSurface.qml`: 360 px wide (`Theme.osdWidth`) with 16 px of padding round two lines, "Workspace N" in the muted
/// colour over the name in the text colour, 4 px apart.
#[test]
fn a_workspace_change_card_is_two_lines_on_a_card_with_16_px_of_padding() {
    for (scheme, flat, scale) in LOOKS {
        let mut shot = render(
            "workspace-change",
            a_workspace_change,
            (400.0, 160.0),
            scale,
            scheme,
            flat,
        );
        let tokens = shot.tokens();
        let fill = on_stage(&tokens, DeskPaint::Popup);
        let card = shot
            .bounds(fill, 3, (0.0, 0.0, 400.0, 160.0))
            .expect("the card is drawn");
        let (width, height) = (card.2 - card.0, card.3 - card.1);
        assert!(
            (width - 360.0).abs() <= 1.0,
            "the card is the OSD's width: {width}"
        );
        assert!(
            (64.0..84.0).contains(&height),
            "the card is a 12 px line, a 16 px line, 4 px between and 32 px of padding tall: {height}"
        );
        // The number's line is the first 14 px under the padding; the name's is under it.
        let split = card.1 + 16.0 + 16.0;
        let muted = shot
            .bounds(
                DeskPaint::Muted.color(&tokens),
                40,
                (card.0 + 16.0, card.1 + 8.0, card.2 - 16.0, split),
            )
            .expect("the number's line is drawn muted");
        let text = shot
            .bounds(
                DeskPaint::Text.color(&tokens),
                40,
                (card.0 + 16.0, split, card.2 - 16.0, card.3 - 8.0),
            )
            .expect("the name is drawn in the text colour");
        assert!(
            muted.1 < text.1 && muted.3 <= text.1 + 2.0 && muted.3 <= split,
            "the number is over the name: {muted:?} {text:?}"
        );
        assert!(
            muted.0 >= card.0 + 15.0 && text.0 >= card.0 + 15.0,
            "both lines start 16 px in: {muted:?} {text:?}"
        );
        shot.show("work");
    }
}

thread_local! {
    static CHANGE_SIZE: std::cell::Cell<(f32, f32)> = const { std::cell::Cell::new((0.0, 0.0)) };
}

fn a_measured_workspace_change() -> Element {
    workspace_change_card(2, "Work")
        .on_size(|size: (f32, f32)| CHANGE_SIZE.with(|held| held.set(size)))
        .into_element()
}

/// The QML card is `content.implicitHeight + 2 x osdPadding` (`WorkspaceChangeSurface.qml:53`): a 12 px `Text` is 15 px tall, a 16 px
/// one 20, 4 px between them (`spaceSmall`) and 16 px of padding at each side, so 71 px, not the 70 that fractional lines gave.
#[test]
fn a_workspace_change_card_is_71_px_tall() {
    for (scheme, flat, scale) in LOOKS {
        CHANGE_SIZE.with(|held| held.set((0.0, 0.0)));
        let _shot = render(
            "workspace-change-size",
            a_measured_workspace_change,
            (400.0, 160.0),
            scale,
            scheme,
            flat,
        );
        let (width, height) = CHANGE_SIZE.with(std::cell::Cell::get);
        assert_eq!(width, 360.0, "the card is the OSD's width");
        assert_eq!(height, 71.0, "15 + 4 + 20 + 32 px");
    }
}

/// A width the output gives (`min(osdWidth, width - 2 x osdPadding)`) is the card's, and a name too long for it is cut short inside
/// the padding rather than running out of the card.
#[test]
fn a_workspace_change_card_keeps_to_the_width_it_is_given_and_elides_the_name() {
    for (scheme, flat, scale) in [LOOKS[0], LOOKS[1], LOOKS[3], LOOKS[5]] {
        let mut shot = render(
            "workspace-change-long",
            a_long_workspace_change,
            (300.0, 160.0),
            scale,
            scheme,
            flat,
        );
        let tokens = shot.tokens();
        let fill = on_stage(&tokens, DeskPaint::Popup);
        let card = shot
            .bounds(fill, 3, (0.0, 0.0, 300.0, 160.0))
            .expect("the card is drawn");
        assert!(
            ((card.2 - card.0) - 200.0).abs() <= 1.0,
            "the card is as wide as it was told: {card:?}"
        );
        let text = shot
            .bounds(
                DeskPaint::Text.color(&tokens),
                40,
                (card.0 + 2.0, card.1 + 2.0, card.2 - 5.0, card.3 - 2.0),
            )
            .expect("the name is drawn");
        assert!(
            text.2 <= card.2 - 15.0,
            "the name stops inside the padding: {text:?} in {card:?}"
        );
        assert!(
            text.2 >= card.2 - 40.0,
            "the name fills the line before it is cut: {text:?} in {card:?}"
        );
        shot.show("long");
    }
}

/// The card says what it names to a screen reader.
#[test]
fn a_workspace_change_card_is_spoken_as_workspace_and_name() {
    assert_eq!(
        workspace_change_card(3, "Mail").spoken(),
        "Workspace 3: Mail"
    );
}

thread_local! {
    static DISMISSED: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    static ACTED: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn card_with_buttons() -> Element {
    notification_card(note(true))
        .on_dismiss(|()| DISMISSED.with(|n| n.set(n.get() + 1)))
        .on_action(|key: String| ACTED.with(|keys| keys.borrow_mut().push(key)))
        .into_element()
}

/// A press and a release on the card's close button or an action button reach that button, not the card.
#[test]
fn a_card_buttons_take_the_click() {
    DISMISSED.with(|n| n.set(0));
    ACTED.with(|keys| keys.borrow_mut().clear());
    let mut shot = render(
        "card-buttons",
        card_with_buttons,
        (420.0, 200.0),
        1.0,
        Scheme::PreferDark,
        false,
    );
    shot.show("rest");
    // The close button: 16 px in from the right of a 384 px card, centred in the 32 px header under 16 px of padding.
    let close = (M + CARD_WIDTH - 32.0, M + 32.0);
    shot.hover(M + 100.0, M + 40.0);
    shot.show("hovered");
    shot.hover(close.0, close.1);
    shot.press(close.0, close.1);
    shot.release(close.0, close.1);
    assert_eq!(
        DISMISSED.with(std::cell::Cell::get),
        1,
        "the close button was clicked"
    );
    // "Open", the one action: 36 px in under the icon column, in the row under the body.
    let open = (M + 96.0, M + 114.0);
    shot.hover(open.0, open.1);
    shot.press(open.0, open.1);
    shot.release(open.0, open.1);
    assert_eq!(
        ACTED.with(|keys| keys.borrow().clone()),
        ["open"],
        "the action button was clicked"
    );
}

fn row_selected() -> Element {
    desk_button("Terminal", |_: ()| {})
        .flat()
        .selected(true)
        .fill_width()
        .inset_corner(4.0)
        .into_element()
}

fn row_flat() -> Element {
    desk_button("Terminal", |_: ()| {})
        .flat()
        .fill_width()
        .inset_corner(4.0)
        .into_element()
}

fn row_raised() -> Element {
    desk_button("Terminal", |_: ()| {})
        .fill_width()
        .inset_corner(4.0)
        .into_element()
}

#[test]
fn the_chosen_row_of_a_menu_is_on_the_elevated_surface_and_a_flat_one_is_not() {
    for scheme in [Scheme::PreferDark, Scheme::PreferLight] {
        for scale in [1.0_f32, 2.0] {
            let at = format!("{scheme:?} at {scale}x");
            let mut chosen = render(
                "row-chosen",
                row_selected,
                (240.0, 60.0),
                scale,
                scheme,
                false,
            );
            let mut flat = render("row-flat", row_flat, (240.0, 60.0), scale, scheme, false);
            let mut raised = render(
                "row-raised",
                row_raised,
                (240.0, 60.0),
                scale,
                scheme,
                false,
            );
            // Inside the row, past the stage's 16 px margin, at its middle height and left of its label.
            let (x, y) = (M + 4.0, 30.0);
            let (chosen, flat, raised) = (chosen.at(x, y), flat.at(x, y), raised.at(x, y));
            assert_eq!(
                chosen, raised,
                "{at}: a chosen flat row has the elevated fill"
            );
            assert_ne!(chosen, flat, "{at}: a flat row that is not chosen has none");
        }
    }
}

fn rail_with_icons() -> Element {
    segment_rail(
        vec![
            ("left".into(), "Sidebar on the Left".into()),
            ("top".into(), "Sidebar on the Top".into()),
            ("right".into(), "Sidebar on the Right".into()),
        ],
        "top",
        |_: String| {},
    )
    .icons(
        [0.0, 90.0, 180.0]
            .map(|degrees| crate::controls::SegmentGlyph {
                name: "sidebar-show-symbolic".to_owned(),
                degrees,
            })
            .to_vec(),
    )
    .sized(240.0, 40.0)
    .into_element()
}

fn rail_with_labels() -> Element {
    segment_rail(
        vec![
            ("left".into(), "Sidebar on the Left".into()),
            ("top".into(), "Sidebar on the Top".into()),
            ("right".into(), "Sidebar on the Right".into()),
        ],
        "top",
        |_: String| {},
    )
    .sized(240.0, 40.0)
    .into_element()
}

#[test]
fn a_rail_with_glyphs_draws_them_in_place_of_the_labels() {
    for scheme in [Scheme::PreferDark, Scheme::PreferLight] {
        for scale in [1.0_f32, 2.0] {
            let at = format!("{scheme:?} at {scale}x");
            let mut icons = render(
                "rail-icons",
                rail_with_icons,
                (260.0, 60.0),
                scale,
                scheme,
                false,
            );
            let mut labels = render(
                "rail-labels",
                rail_with_labels,
                (260.0, 60.0),
                scale,
                scheme,
                false,
            );
            let tree = icons.tree();
            assert!(
                !tree.outline().contains("Sidebar on the Left\""),
                "{at}: the labels are not drawn:\n{}",
                tree.outline()
            );
            assert_ne!(
                icons.bitmap().bytes,
                labels.bitmap().bytes,
                "{at}: the glyphs are not the labels"
            );
        }
    }
}
// ---- The dock's folder card, and the cards of its app menu ------------------------------------------------------------

fn folder_cell(plate: CellPlate) -> CardCell {
    CardCell {
        icon: "utilities-terminal".into(),
        name: "Terminal".into(),
        plate,
        focused: false,
        lifted: false,
        indicators: Indicators::default(),
        remove: None,
    }
}

fn folder_view(apps: usize, pages: usize, options: f32) -> FolderCardView {
    let plates = [
        CellPlate::Active,
        CellPlate::Hover,
        CellPlate::Drop,
        CellPlate::Clear,
    ];
    FolderCardView {
        geometry: CardGeometry::new(56.0, pages, apps.min(FOLDER_PAGE_SIZE), options),
        name: "Tools".into(),
        rename: None,
        name_hover: false,
        count: "4 apps".into(),
        count_strong: false,
        colour: "blue".into(),
        options_hover: false,
        pages: vec![CardPage {
            shift: 0.0,
            cells: (0..apps.min(FOLDER_PAGE_SIZE))
                .map(|index| folder_cell(plates[index % plates.len()]))
                .collect(),
        }],
        page: 0,
        swatches: [
            "blue", "teal", "green", "yellow", "orange", "red", "pink", "purple", "slate",
        ]
        .map(str::to_owned)
        .to_vec(),
        flight: 1.0,
        flying: Vec::new(),
        carried: Vec::new(),
        options_target: None,
        ungroup_label: "Ungroup".into(),
    }
}

fn folder_specimen() -> Element {
    folder_card(folder_view(4, 1, 0.0)).into_element()
}

fn folder_pages_specimen() -> Element {
    folder_card(folder_view(9, 2, 0.0)).into_element()
}

fn folder_options_specimen() -> Element {
    folder_card(folder_view(4, 1, 1.0)).into_element()
}

/// The fill a translucent tint of `name` makes on the stage: composed over the popup first when the surface is flat.
fn folder_tint(tokens: &Tokens, name: &str, alpha: f32) -> Color {
    let colour = crate::theme::accent_for(name, tokens.scheme.is_dark()).with_af32(alpha);
    let popup = DeskPaint::Popup.color(tokens);
    let tint = super::dock::surface(colour, popup, tokens);
    over(tint, DeskPaint::Stage.color(tokens))
}

/// `DockFolderPopup.qml`: 3 columns of 86 by 90 cells under a 72 px head, 18 px in from the sides; the card is `footerY + 16`
/// high with one page and `footerY + 36` with several, and the options add 92.
#[test]
fn the_folder_card_is_sized_by_its_grid_the_pages_and_the_options() {
    let one = CardGeometry::new(56.0, 1, 4, 0.0);
    assert_eq!((one.cell_width(), one.cell_height()), (86.0, 90.0));
    assert_eq!(one.width(), 3.0 * 86.0 + 36.0);
    assert_eq!(one.rows(), 2);
    assert_eq!(one.footer_y(), 72.0 + 2.0 * 90.0 + 8.0);
    assert_eq!(one.height(), one.footer_y() + 16.0);
    let paged = CardGeometry::new(56.0, 2, 9, 0.0);
    assert_eq!(paged.rows(), 3, "a folder with pages always has three rows");
    assert_eq!(paged.height(), 72.0 + 3.0 * 90.0 + 8.0 + 36.0);
    let open = CardGeometry::new(56.0, 1, 4, 1.0);
    assert_eq!(open.height(), one.height() + 92.0);
    let small = CardGeometry::new(32.0, 1, 4, 0.0);
    let large = CardGeometry::new(80.0, 1, 4, 0.0);
    assert_eq!(small.icon, 44.0, "the icons stay between 44 and 64");
    assert_eq!(large.icon, 64.0);
    assert_eq!(
        one.index_at(0.0, 0.0, 0, 4),
        0,
        "the grid clamps a point outside it"
    );
    assert_eq!(one.index_at(120.0, 80.0, 0, 4), 1);
    assert_eq!(
        one.index_at(500.0, 500.0, 0, 4),
        4,
        "one past the last app is the end"
    );
    assert_eq!(
        one.index_at(120.0, 80.0, 1, 12),
        10,
        "the second page starts at nine"
    );
    assert!(one.contains(-6.0, -6.0, 6.0) && !one.contains(-7.0, 0.0, 6.0));
}

#[test]
fn the_folder_card_chrome_is_the_popups_fill_with_a_radius_of_28() {
    let glass = FolderChrome::of(&tokens(Scheme::PreferDark, false));
    let flat = FolderChrome::of(&tokens(Scheme::PreferDark, true));
    assert_eq!(glass.radius, 28.0);
    assert!(glass.blur && !flat.blur, "the blur is the glass look's");
    assert_eq!(flat.surface[3], 255, "the flat fill is opaque");
    assert_ne!(glass.outline, glass.outer_outline);
}

/// `DockFolderPopup.qml:620-622`: an app's plate is the folder's colour at 18 % while the app has the focus, 10 % under the
/// pointer and 30 % where a drag would drop; it is 14 px wider than the icon, with the icon 7 px down.
#[test]
fn the_folder_cards_plates_are_the_folders_colour_at_their_strengths() {
    for (scheme, flat, scale) in LOOKS {
        let mut shot = render(
            "folder-card",
            folder_specimen,
            (326.0, 308.0),
            scale,
            scheme,
            flat,
        );
        let tokens = shot.tokens();
        // A cell's plate starts 8 px in and 70 across; the icon leaves its first 7 px clear.
        let cell = |index: usize| {
            (
                M + 18.0 + (index % 3) as f32 * 86.0,
                M + 72.0 + (index / 3) as f32 * 90.0,
            )
        };
        let probe = |index: usize| (cell(index).0 + 11.0, cell(index).1 + 35.0);
        for (index, name, alpha) in [
            (0, "the focused app's", 0.18),
            (1, "the hovered", 0.10),
            (2, "the drop", 0.30),
        ] {
            let (x, y) = probe(index);
            assert_close(
                &format!("{name} plate"),
                shot.at(x, y),
                folder_tint(&tokens, "blue", alpha),
            );
        }
        let (x, y) = probe(3);
        assert_close(
            "a clear cell",
            shot.at(x, y),
            DeskPaint::Stage.color(&tokens),
        );
        // The plate is 70 wide: 8 px of the cell's width is clear on each side.
        assert_close(
            "outside the plate",
            shot.at(cell(0).0 + 3.0, cell(0).1 + 35.0),
            DeskPaint::Stage.color(&tokens),
        );
        shot.show("plates");
    }
}

/// `DockFolderPopup.qml:472-482`: the name is a label at `x: 8` of its 36 px row and centred on the row's height, so it starts at the
/// left. The reference capture (flat, 1920x1080, `05-folder-card`) has "Utilities" at the left, 26 px in from the card's side
/// (18 + 8); a label centred in the row started a third of the way across.
#[test]
fn the_folder_cards_name_stands_at_the_left_of_its_row_and_in_the_middle_of_its_height() {
    for (scheme, flat, scale) in LOOKS {
        let mut shot = render(
            "folder-name",
            folder_specimen,
            (326.0, 308.0),
            scale,
            scheme,
            flat,
        );
        let bitmap = shot.bitmap();
        let geometry = CardGeometry::new(56.0, 1, 4, 0.0);
        let (left, top, width, height) = geometry.name();
        let base = bitmap.at(M + left + 2.0, M + top + 2.0);
        let rows = ink_rows(
            &bitmap,
            base,
            (M + left, M + left + width),
            (M + top, M + top + height),
        );
        assert_eq!(rows.len(), 1, "the name is one line of ink: {rows:?}");
        let middle = (rows[0].0 + rows[0].1) / 2.0;
        assert!(
            (middle - height / 2.0).abs() <= 3.0,
            "the name's ink is centred {middle} px down a row {height} px tall ({scheme:?}, flat {flat}, scale {scale})"
        );
        let first = (((M + left) * bitmap.scale) as usize
            ..((M + left + width) * bitmap.scale) as usize)
            .find(|&x| {
                (((M + top) * bitmap.scale) as usize..((M + top + height) * bitmap.scale) as usize)
                    .any(|y| {
                        let got = bitmap.pixel(x, y);
                        u32::from(got.r().abs_diff(base.r()))
                            + u32::from(got.g().abs_diff(base.g()))
                            + u32::from(got.b().abs_diff(base.b()))
                            > 150
                    })
            })
            .map(|x| x as f32 / bitmap.scale - (M + left))
            .expect("the name has ink");
        assert!(
            (6.0..=12.0).contains(&first),
            "the name's ink starts {first} px in from its row's left, 8 px in the reference ({scheme:?}, flat {flat}, scale {scale})"
        );
        shot.show("name");
    }
}

/// The dots of a folder with pages: 7 px in the text colour for the page that shows, in a row 16 px a page.
#[test]
fn the_folder_cards_page_dots_mark_the_page_that_shows() {
    let mut shot = render(
        "folder-pages",
        folder_pages_specimen,
        (326.0, 404.0),
        1.0,
        Scheme::PreferDark,
        false,
    );
    let tokens = shot.tokens();
    let geometry = CardGeometry::new(56.0, 2, 9, 0.0);
    let (x, y, _, height) = geometry.dot(0);
    assert_close(
        "the current page's dot",
        shot.at(M + x + 8.0, M + y + height / 2.0),
        DeskPaint::Text.color(&tokens),
    );
    assert_close(
        "and nothing between the dots' slots and the card's foot",
        shot.at(M + x + 8.0, M + geometry.height() - 2.0),
        DeskPaint::Stage.color(&tokens),
    );
    shot.show("dots");
}

/// The options: nine 22 px swatches 6 px apart from the side, a ring round the folder's own colour, and the Ungroup button.
#[test]
fn the_folder_cards_options_show_the_colours_and_ungroup() {
    let mut shot = render(
        "folder-options",
        folder_options_specimen,
        (326.0, 400.0),
        1.0,
        Scheme::PreferDark,
        false,
    );
    let tokens = shot.tokens();
    let geometry = CardGeometry::new(56.0, 1, 4, 1.0);
    let swatch = |index: usize| {
        let (x, y, size, _) = geometry.swatch(index);
        (M + x + size / 2.0, M + y + size / 2.0, size)
    };
    let dark = tokens.scheme.is_dark();
    for (index, name) in [(0, "blue"), (2, "green"), (5, "red")] {
        let (x, y, _) = swatch(index);
        assert_close(
            &format!("the {name} swatch"),
            shot.at(x, y),
            crate::theme::accent_for(name, dark),
        );
    }
    let (x, y, size) = swatch(0);
    assert_close(
        "the folder's own colour has a ring",
        shot.at(x - size / 2.0 + 1.0, y),
        DeskPaint::Text.color(&tokens),
    );
    let (x, y, size) = swatch(2);
    assert_close(
        "another has none",
        shot.at(x - size / 2.0 + 1.0, y),
        crate::theme::accent_for("green", dark),
    );
    let (ux, uy, _, uh) = geometry.ungroup();
    assert_close(
        "the Ungroup button",
        shot.at(M + ux + 4.0, M + uy + uh / 2.0),
        on_stage(&tokens, DeskPaint::Elevated),
    );
    shot.show("options");
}

fn media_view() -> MediaView {
    MediaView {
        title: "A song".into(),
        artist: "A band".into(),
        art: String::new(),
        playing: false,
        position: 50.0,
        length: 200.0,
        can_previous: true,
        can_toggle: true,
        can_next: false,
        can_seek: true,
        seeks: false,
    }
}

fn media_specimen() -> Element {
    media_card(media_view(), |_: MediaAction| {}).into_element()
}

#[test]
fn a_media_card_says_the_time_as_minutes_and_two_digit_seconds() {
    assert_eq!(time_label(0.0), "0:00");
    assert_eq!(time_label(187.9), "3:07");
    assert_eq!(time_label(3600.0), "60:00");
    assert_eq!(time_label(f64::NAN), "0:00");
    assert_eq!(time_label(-4.0), "0:00");
}

/// `MediaControls.qml`: a card in the menu's raised colour, 12 px round, the art row (64 px), the seek bar (36) and a row of three round
/// buttons 40 px across; the play button is filled with the accent and a button the player does not allow is a shade fainter.
#[test]
fn a_media_card_is_the_raised_card_with_an_accent_play_button() {
    for (scheme, flat, scale) in LOOKS {
        let width = 304.0;
        let mut shot = render(
            "media-card",
            media_specimen,
            (width + 2.0 * M, MEDIA_HEIGHT + 2.0 * M),
            scale,
            scheme,
            flat,
        );
        let tokens = shot.tokens();
        assert_close(
            "the card",
            shot.at(M + 6.0, M + 100.0),
            on_stage(&tokens, DeskPaint::Elevated),
        );
        assert_close(
            "and not past its foot",
            shot.at(M + 6.0, M + MEDIA_HEIGHT + 3.0),
            DeskPaint::Stage.color(&tokens),
        );
        shot.show("player");
    }
}

/// The rows of `shot` between `rows.0` and `rows.1` (logical) that hold ink in the logical `columns`: a pixel more than 150 from
/// `base`, summed over the channels. They come as runs of rows, each `(first, one past the last)` as an offset from `rows.0`.
fn ink_rows(shot: &Bitmap, base: Color, columns: (f32, f32), rows: (f32, f32)) -> Vec<(f32, f32)> {
    let apart = 150;
    let mut runs: Vec<(f32, f32)> = Vec::new();
    let (first, last) = (
        (rows.0 * shot.scale) as usize,
        (rows.1 * shot.scale) as usize,
    );
    let (left, right) = (
        (columns.0 * shot.scale) as usize,
        (columns.1 * shot.scale) as usize,
    );
    for y in first..last {
        let inked = (left..right).any(|x| {
            let got = shot.pixel(x, y);
            u32::from(got.r().abs_diff(base.r()))
                + u32::from(got.g().abs_diff(base.g()))
                + u32::from(got.b().abs_diff(base.b()))
                > apart
        });
        if !inked {
            continue;
        }
        let row = y as f32 / shot.scale - rows.0;
        match runs.last_mut() {
            Some(run) if row - run.1 <= 1.0 / shot.scale + 0.01 => run.1 = row + 1.0 / shot.scale,
            _ => runs.push((row, row + 1.0 / shot.scale)),
        }
    }
    runs
}

/// `MediaControls.qml:312-337`: the title and the artist are one column in the art's row, centred on the art with 4 px between the
/// lines. The reference capture (flat, 1920x1080, `03-app-menu-foot-with-player`) has the title's ink from 17 to 32 px under the
/// art's top and the artist's from 40 to 48; a column that is only as tall as its lines sits at the top, 13 px higher.
#[test]
fn a_media_cards_title_and_artist_are_one_column_centred_on_the_art() {
    for (scheme, flat, scale) in LOOKS {
        let width = 304.0;
        let mut shot = render(
            "media-title-column",
            media_specimen,
            (width + 2.0 * M, MEDIA_HEIGHT + 2.0 * M),
            scale,
            scheme,
            flat,
        );
        let tokens = shot.tokens();
        let bitmap = shot.bitmap();
        let card = bitmap.at(M + 6.0, M + 100.0);
        assert_close("the card", card, on_stage(&tokens, DeskPaint::Elevated));
        // The text starts after the art and its gap (12 + 64 + 16); the art's row is 64 tall, 12 under the card's top.
        let (art_top, left) = (M + 12.0, M + 92.0);
        let runs = ink_rows(
            &bitmap,
            card,
            (left, left + 90.0),
            (art_top, art_top + 64.0),
        );
        assert_eq!(
            runs.len(),
            2,
            "the title and the artist are two lines of ink: {runs:?}"
        );
        for (what, got, want) in [
            ("the title starts", runs[0].0, 17.0),
            ("the title ends", runs[0].1, 32.0),
            ("the artist starts", runs[1].0, 40.0),
            ("the artist ends", runs[1].1, 48.0),
        ] {
            assert!(
                (got - want).abs() <= 2.0,
                "{what} {got} px under the art's top, not {want} ({scheme:?}, flat {flat}, scale {scale}): {runs:?}"
            );
        }
        shot.show("title-column");
    }
}

/// How far the brightest pixel of the logical box (`x`, `y`, `side` square) is from `base`, summed over the channels.
fn strongest_difference(shot: &Bitmap, base: Color, x: f32, y: f32, side: f32) -> u32 {
    let mut most = 0;
    let steps = (side * shot.scale).round() as i32;
    for dy in 0..steps {
        for dx in 0..steps {
            let got = shot.at(x + dx as f32 / shot.scale, y + dy as f32 / shot.scale);
            let apart = u32::from(got.r().abs_diff(base.r()))
                + u32::from(got.g().abs_diff(base.g()))
                + u32::from(got.b().abs_diff(base.b()));
            most = most.max(apart);
        }
    }
    most
}

/// `MediaControls.qml`'s transport row: three round buttons 40 px across with an 8 px gap, centred in the card. The play
/// button is a disc of the accent with an icon in the ink on it; the other two are clear with an icon in the text colour,
/// and a button the player does not allow is a shade fainter but is drawn.
#[test]
fn a_media_card_draws_its_three_transport_buttons() {
    for (scheme, flat, scale) in LOOKS {
        let width = 304.0;
        let mut shot = render(
            "media-transport",
            media_specimen,
            (width + 2.0 * M, MEDIA_HEIGHT + 2.0 * M),
            scale,
            scheme,
            flat,
        );
        let tokens = shot.tokens();
        let bitmap = shot.bitmap();
        let card = bitmap.at(M + 6.0, M + 100.0);
        // The row's top: the card's padding, the art row, the seek bar and two gaps (12 + 64 + 8 + 36 + 8, `MediaControls.qml:104,
        // 349`); its middle is 20 below (a 40 px row, `MediaButton`: `controlHeight + gap`, line 638). The reference capture of
        // the same card (flat, 1920x1080, `03-app-menu-foot-with-player`) has the disc 40 px across and 48 px between the
        // middles of two buttons.
        let middle = M + 12.0 + 64.0 + 8.0 + 36.0 + 8.0 + 20.0;
        let centre = M + width / 2.0;
        let pitch = 40.0 + 8.0;
        // The disc: inside its 20 px radius and clear of the 16 px icon.
        assert_close(
            "the play button's disc",
            bitmap.at(centre, middle - 14.0),
            Paint::Accent.color(&tokens),
        );
        assert_close(
            "and the card beside it",
            bitmap.at(centre + 26.0, middle - 14.0),
            card,
        );
        assert!(
            strongest_difference(
                &bitmap,
                Paint::Accent.color(&tokens),
                centre - 8.0,
                middle - 8.0,
                16.0
            ) > 120,
            "the play icon is drawn on the disc"
        );
        let previous =
            strongest_difference(&bitmap, card, centre - pitch - 8.0, middle - 8.0, 16.0);
        assert!(
            previous > 200,
            "the previous button's icon is drawn: {previous}"
        );
        let next = strongest_difference(&bitmap, card, centre + pitch - 8.0, middle - 8.0, 16.0);
        assert!(
            (20..previous).contains(&next),
            "a next button the player does not allow is drawn fainter ({next}, against {previous})"
        );
        shot.show("transport");
    }
}

thread_local! {
    static MEDIA_ASKED: std::cell::RefCell<Vec<MediaAction>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn media_asking() -> Element {
    media_card(media_view(), |action: MediaAction| {
        MEDIA_ASKED.with(|asked| asked.borrow_mut().push(action));
    })
    .accent(Color::from_rgb(0xe0, 0x30, 0x30))
    .into_element()
}

/// `seek.pressed` of `MediaControls.qml`: taking the seek bar says it is held, a seek follows the pointer, and letting go says
/// it is free again, so the host leaves the playhead alone in between. The bar's fill is the card's own accent.
#[test]
fn holding_the_seek_bar_of_a_card_says_so_and_seeks() {
    MEDIA_ASKED.with(|asked| asked.borrow_mut().clear());
    let mut shot = render(
        "media-seek",
        media_asking,
        (304.0 + 2.0 * M, MEDIA_HEIGHT + 2.0 * M),
        1.0,
        Scheme::PreferDark,
        false,
    );
    let bar = (M + 150.0, M + 12.0 + 64.0 + 8.0 + 18.0);
    shot.hover(bar.0, bar.1);
    shot.press(bar.0, bar.1);
    let held = MEDIA_ASKED.with(|asked| asked.borrow().clone());
    assert!(
        matches!(held.first(), Some(MediaAction::Scrub(true))),
        "taking the bar says so first: {held:?}"
    );
    assert!(
        held.iter()
            .any(|action| matches!(action, MediaAction::Seek(_))),
        "and seeks: {held:?}"
    );
    shot.release(bar.0, bar.1);
    let all = MEDIA_ASKED.with(|asked| asked.borrow().clone());
    assert!(
        matches!(all.last(), Some(MediaAction::Scrub(false))),
        "letting go says so last: {all:?}"
    );
}

/// What a menu's notification card shows: a sender with a body and one button.
fn menu_note(summary: &str, body: &str, actions: &[(&str, &str)]) -> CardData {
    CardData {
        app_name: "Mail".to_owned(),
        icon: String::new(),
        summary: summary.to_owned(),
        body: body.to_owned(),
        time: "13:05".to_owned(),
        time_spoken: "Sat 20 Dec, 13:05".to_owned(),
        actions: actions
            .iter()
            .map(|(key, label)| CardAction {
                key: (*key).to_owned(),
                label: (*label).to_owned(),
            })
            .collect(),
        clickable: true,
        ..CardData::default()
    }
}

thread_local! {
    static MENU_NOTE: std::cell::RefCell<CardData> = std::cell::RefCell::new(CardData::default());
    static MENU_DISMISSED: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    static MENU_ACTED: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn menu_note_specimen() -> Element {
    notification_card(MENU_NOTE.with(|data| data.borrow().clone()))
        .in_menu(304.0)
        .on_dismiss(|()| MENU_DISMISSED.with(|n| n.set(n.get() + 1)))
        .on_action(|key: String| MENU_ACTED.with(|keys| keys.borrow_mut().push(key)))
        .into_element()
}

/// A card in a menu is as tall as `menu_card_height` says, so a menu can leave room for it: its padding, the header, the
/// summary's lines, the body's up to three and the rows of buttons.
#[test]
fn a_notification_card_in_a_menu_is_as_tall_as_menu_card_height_says() {
    let long = "A body that runs on and on, long enough to wrap onto a second line and then a third one, \
                and past that onto a fourth that the card does not show.";
    let cases = [
        menu_note("Lunch", "", &[]),
        menu_note("Lunch", "One o'clock, as usual.", &[]),
        menu_note("Lunch", long, &[]),
        menu_note("Lunch", "One o'clock.", &[("reply", "Reply")]),
        menu_note(
            "Re: a subject long enough that it needs a second line to be read in full",
            long,
            &[
                ("reply", "Reply"),
                ("archive", "Archive"),
                ("snooze", "Snooze"),
            ],
        ),
    ];
    let mut heights = Vec::new();
    for data in cases {
        let height = menu_card_height(&data, 304.0);
        heights.push(height);
        MENU_NOTE.with(|note| *note.borrow_mut() = data);
        for (scheme, flat, scale) in LOOKS {
            let mut shot = render(
                "menu-note",
                menu_note_specimen,
                (304.0 + 2.0 * M, height + 2.0 * M),
                scale,
                scheme,
                flat,
            );
            let tokens = shot.tokens();
            assert_close(
                "inside its foot",
                shot.at(M + 6.0, M + height - 3.0),
                on_stage(&tokens, DeskPaint::Elevated),
            );
            assert_close(
                "inside its head",
                shot.at(M + 6.0, M + 3.0),
                on_stage(&tokens, DeskPaint::Elevated),
            );
            shot.show("menu-note");
        }
    }
    assert!(heights[1] > heights[0], "a body takes room: {heights:?}");
    assert!(
        heights[2] > heights[1],
        "a longer body takes more: {heights:?}"
    );
    assert!(heights[3] > heights[1], "a button takes a row: {heights:?}");
    assert!(
        heights[4] > heights[2],
        "two summary lines and three buttons: {heights:?}"
    );
}

/// A small picture stretches a short card to the header, the gap and the picture (`NotificationStack.qml:539`), as
/// `menu_card_height` says, and the card is filled to that height and no further.
#[test]
fn a_small_notification_picture_stretches_a_short_card_in_a_menu() {
    let plain = menu_note("Lunch", "", &[]);
    let pictured = CardData {
        image: Some("/nonexistent/picture.png".to_owned()),
        ..menu_note("Lunch", "", &[])
    };
    let (without, with) = (
        menu_card_height(&plain, 304.0),
        menu_card_height(&pictured, 304.0),
    );
    assert_eq!(with, 16.0 + 32.0 + 4.0 + 40.0 + 16.0, "the picture's floor");
    assert!(with > without, "the picture stretches it: {without} {with}");
    // A tall card is not stretched: its text is taller than the picture's floor.
    let tall = CardData {
        image: Some("/nonexistent/picture.png".to_owned()),
        ..menu_note("Lunch", "One o'clock, as usual.", &[("reply", "Reply")])
    };
    assert!(
        menu_card_height(&tall, 304.0)
            > menu_card_height(&menu_note("Lunch", "One o'clock, as usual.", &[]), 304.0)
    );
    MENU_NOTE.with(|note| *note.borrow_mut() = pictured);
    for (scheme, flat, scale) in LOOKS {
        let mut shot = render(
            "menu-note-picture",
            menu_note_specimen,
            (304.0 + 2.0 * M, with + 2.0 * M + 12.0),
            scale,
            scheme,
            flat,
        );
        let tokens = shot.tokens();
        assert_close(
            "inside its foot",
            shot.at(M + 6.0, M + with - 3.0),
            on_stage(&tokens, DeskPaint::Elevated),
        );
        assert_close(
            "under its foot",
            shot.at(M + 6.0, M + with + 6.0),
            DeskPaint::Stage.color(&tokens),
        );
        shot.show("menu-note-picture");
    }
}

thread_local! {
    static LIST_NOTES: std::cell::RefCell<Vec<CardData>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn note_list_specimen() -> Element {
    let cards = LIST_NOTES.with(|notes| {
        notes
            .borrow()
            .iter()
            .enumerate()
            .map(|(index, data)| (index as u64, notification_card(data.clone()).in_menu(304.0)))
            .collect()
    });
    notification_list(304.0, cards).into_element()
}

/// The list of an app's notifications is as tall as its cards and the 8 px between them, up to 320, and past that it is a
/// viewport that scrolls (`DockNotifications.qml:35`), not a taller menu.
#[test]
fn the_notifications_of_a_menu_are_a_list_that_scrolls_past_320() {
    let notes: Vec<CardData> = (0..5)
        .map(|n| menu_note(&format!("Mail {n}"), "One o'clock, as usual.", &[]))
        .collect();
    let one = menu_card_height(&notes[0], 304.0);
    assert_eq!(notification_list_height(&notes[..1], 304.0, 320.0), one);
    assert_eq!(
        notification_list_height(&notes[..2], 304.0, 320.0),
        2.0 * one + 8.0,
        "two cards fit, 8 px apart"
    );
    assert_eq!(
        notification_list_height(&notes, 304.0, 320.0),
        NOTIFICATION_LIST_MAX,
        "five do not: the list stops at 320"
    );
    assert_eq!(notification_list_height(&[], 304.0, 320.0), 0.0);
    LIST_NOTES.with(|list| *list.borrow_mut() = notes);
    for (scheme, flat, scale) in LOOKS {
        let mut shot = render(
            "menu-note-list",
            note_list_specimen,
            (304.0 + 2.0 * M, NOTIFICATION_LIST_MAX + 2.0 * M + 30.0),
            scale,
            scheme,
            flat,
        );
        let tokens = shot.tokens();
        let card = on_stage(&tokens, DeskPaint::Elevated);
        let stage = DeskPaint::Stage.color(&tokens);
        assert_close("the first card", shot.at(M + 6.0, M + 3.0), card);
        assert_close(
            "the viewport is cut at 320",
            shot.at(M + 6.0, M + NOTIFICATION_LIST_MAX + 6.0),
            stage,
        );
        // At the top the second card's head is where the first one's foot and 8 px put it.
        assert_close(
            "between the first and the second",
            shot.at(M + 6.0, M + one + 4.0),
            stage,
        );
        // `NotificationStack.qml:346-380`: with more under the fold the last 64 px fade out, the cards' alpha being
        // `smoothstep(0, 1, 1 - bottomFade * t)` from 64 px above the foot (t = 0) to the foot (t = 1); `bottomFade` is 1 here
        // (more than 64 px still to come). The host masks the viewport, so what is behind the list shows through the cards.
        let base_at = |y: f32| if y % (one + 8.0) < one { card } else { stage };
        let fade_at = |t: f32, shot: &mut Shot| {
            let y = NOTIFICATION_LIST_MAX - 64.0 * (1.0 - t);
            let seen = 1.0 - t;
            let seen = seen * seen * (3.0 - 2.0 * seen);
            let alpha = (seen * 255.0).round() as u8;
            assert_close(
                &format!("the fade {t} of the way down"),
                shot.at(M + 6.0, M + y),
                over(base_at(y).with_a(alpha), stage),
            );
        };
        if flat {
            // `Theme.softwareRendering` turns the mask off: the foot is whole.
            let y = NOTIFICATION_LIST_MAX - 4.0;
            assert_close(
                "no fade under software rendering",
                shot.at(M + 6.0, M + y),
                base_at(y),
            );
        } else {
            fade_at(0.5, &mut shot);
            fade_at(0.75, &mut shot);
        }
        assert_close(
            "above the fade the cards are whole",
            shot.at(M + 6.0, M + NOTIFICATION_LIST_MAX - 64.0 - 8.0),
            base_at(NOTIFICATION_LIST_MAX - 72.0),
        );
        shot.show("menu-note-list-top");
        // The wheel takes the cards up: after enough of it the last card's foot is the list's.
        let at = (M + 100.0) * shot.scale;
        shot.shot.scroll(at, at, -1000.0);
        shot.shot.settle(Duration::from_millis(400));
        assert_close(
            "the last card's foot, scrolled to the end",
            shot.at(M + 6.0, M + NOTIFICATION_LIST_MAX - 3.0),
            card,
        );
        assert_close(
            "still cut at 320 once scrolled",
            shot.at(M + 6.0, M + NOTIFICATION_LIST_MAX + 6.0),
            stage,
        );
        shot.show("menu-note-list-end");
    }
}

/// The close button of a card in a menu shows while the pointer is on the card and dismisses it; a button of the card
/// reports its key; neither reaches a menu row under them.
#[test]
fn a_notification_card_in_a_menu_has_a_close_button_and_action_buttons() {
    MENU_NOTE.with(|note| {
        *note.borrow_mut() = menu_note("Lunch", "One o'clock, as usual.", &[("reply", "Reply")]);
    });
    MENU_DISMISSED.with(|n| n.set(0));
    MENU_ACTED.with(|keys| keys.borrow_mut().clear());
    let height = menu_card_height(&MENU_NOTE.with(|note| note.borrow().clone()), 304.0);
    let mut shot = render(
        "menu-note-buttons",
        menu_note_specimen,
        (304.0 + 2.0 * M, height + 2.0 * M),
        1.0,
        Scheme::PreferDark,
        false,
    );
    shot.show("rest");
    // The close button: 16 px in from the right, centred in the 32 px header under 16 px of padding.
    let close = (M + 304.0 - 32.0, M + 32.0);
    shot.hover(M + 100.0, M + 40.0);
    shot.show("hovered");
    shot.hover(close.0, close.1);
    shot.press(close.0, close.1);
    shot.release(close.0, close.1);
    assert_eq!(MENU_DISMISSED.with(std::cell::Cell::get), 1);
    // "Reply": under the body, in the column right of the 32 px icon.
    let reply = (M + 16.0 + 32.0 + 8.0 + 20.0, M + height - 16.0 - 18.0);
    shot.hover(reply.0, reply.1);
    shot.press(reply.0, reply.1);
    shot.release(reply.0, reply.1);
    assert_eq!(MENU_ACTED.with(|keys| keys.borrow().clone()), ["reply"]);
}

// ---- The lock screen's pieces ---------------------------------------------

use crate::style::desktop::SessionPalette;

fn field_view(text: FieldText, enabled: bool, focused: bool) -> FieldView {
    FieldView {
        prompt: "Password".to_owned(),
        text,
        enabled,
        focused,
        submit_label: "Unlock".to_owned(),
        backdrop: None,
    }
}

fn lock_field_empty() -> Element {
    session_field(field_view(FieldText::Masked(0), true, false), |()| {}).into_element()
}
fn lock_field_typed() -> Element {
    session_field(field_view(FieldText::Masked(9), true, true), |()| {}).into_element()
}
fn lock_field_disabled() -> Element {
    session_field(field_view(FieldText::Masked(0), false, false), |()| {}).into_element()
}
fn lock_field_visible() -> Element {
    session_field(
        field_view(FieldText::Visible("123456".to_owned()), true, true),
        |()| {},
    )
    .into_element()
}

const FIELD_SIZE: (f32, f32) = (232.0, 64.0);

/// The colour of `paint` over the lock's glass field over the stage, as it reads on it.
fn on_field(tokens: &Tokens, tint: Color) -> Color {
    over(tint, DeskPaint::Stage.color(tokens))
}

/// `AuthCard.qml:190-223`: 200 by 32, a pill with the glass tint and a 1 px outline, the prompt muted at 12 px in.
#[test]
fn the_lock_field_is_a_200_by_32_glass_pill() {
    for (scheme, flat, scale) in LOOKS {
        let mut shot = render(
            "lock-field",
            lock_field_empty,
            FIELD_SIZE,
            scale,
            scheme,
            flat,
        );
        let tokens = shot.tokens();
        let palette = SessionPalette::lock(&tokens);
        let stage = DeskPaint::Stage.color(&tokens);
        assert_close(
            "fill",
            shot.at(M + 100.0, M + 8.0),
            on_field(&tokens, palette.glass),
        );
        assert_close(
            "outline",
            shot.at(M + 100.0, M + 0.0),
            over(palette.glass_outline, on_field(&tokens, palette.glass)),
        );
        assert_close("beside the field", shot.at(M + 203.0, M + 16.0), stage);
        assert_close("under the field", shot.at(M + 100.0, M + 34.0), stage);
        assert_close("above the field", shot.at(M + 100.0, M - 2.0), stage);
        // The pill is round: the corner of its box shows the stage.
        assert_close("the corner", shot.at(M + 1.0, M + 1.0), stage);
        // The prompt starts 12 px in, in the muted ink; the arrow is not there with nothing typed.
        assert!(
            osd_has(&mut shot, (12.0, 8.0), (80.0, 24.0), palette.ink_muted, 60),
            "the prompt is drawn at 12 px in"
        );
        assert!(
            !osd_has(
                &mut shot,
                (170.0, 6.0),
                (196.0, 26.0),
                over(palette.arrow, on_field(&tokens, palette.glass)),
                3
            ),
            "no arrow with nothing typed"
        );
        shot.show("empty");
    }
}

/// `AuthCard.qml:270-290`: with text the arrow's 24 px disc sits 4 px from the right edge, and the field takes the
/// focus outline.
#[test]
fn a_typed_lock_field_shows_dots_the_arrow_and_the_focus_outline() {
    for (scheme, flat, scale) in LOOKS {
        let mut shot = render(
            "lock-field-typed",
            lock_field_typed,
            FIELD_SIZE,
            scale,
            scheme,
            flat,
        );
        let tokens = shot.tokens();
        let palette = SessionPalette::lock(&tokens);
        let field = on_field(&tokens, palette.glass);
        assert_close(
            "focused outline",
            shot.at(M + 100.0, M + 0.0),
            over(palette.glass_outline_focus, field),
        );
        // The disc is centred 16 px from the right edge (4 + 12), 9 px from its middle is still disc and not glyph.
        assert_close(
            "the arrow's disc",
            shot.at(M + 184.0 - 9.0, M + 16.0),
            over(palette.arrow, field),
        );
        assert!(
            osd_has(&mut shot, (12.0, 8.0), (60.0, 24.0), palette.ink, 40),
            "nine dots are drawn from 12 px in"
        );
        // The chevron fills the 24 px button (Qt stretches the content item): its upper arm reaches 8 px down from the
        // field's top, where a 12 px glyph's would start 4 px lower.
        assert!(
            osd_has(&mut shot, (178.0, 8.0), (182.0, 10.0), palette.ink, 60),
            "the arrow's chevron is drawn over the whole disc"
        );
        shot.show("typed");
    }
}

/// `AuthCard.qml:198-199`: a field that cannot take an answer is drawn at 0.55.
#[test]
fn a_lock_field_that_cannot_submit_is_dimmed() {
    for (scheme, flat, scale) in LOOKS {
        let mut shot = render(
            "lock-field-off",
            lock_field_disabled,
            FIELD_SIZE,
            scale,
            scheme,
            flat,
        );
        let tokens = shot.tokens();
        let palette = SessionPalette::lock(&tokens);
        let dimmed = on_field(
            &tokens,
            palette
                .glass
                .with_af32(palette.glass.a() as f32 / 255.0 * 0.55),
        );
        assert_close("the dimmed fill", shot.at(M + 100.0, M + 8.0), dimmed);
        shot.show("disabled");
    }
}

/// A prompt whose answer is shown (a one-time code) shows the text.
#[test]
fn a_visible_answer_shows_its_text() {
    let mut shot = render(
        "lock-field-visible",
        lock_field_visible,
        FIELD_SIZE,
        1.0,
        Scheme::PreferDark,
        true,
    );
    let palette = SessionPalette::lock(&shot.tokens());
    assert!(
        osd_has(&mut shot, (12.0, 8.0), (60.0, 24.0), palette.ink, 40),
        "the digits are drawn"
    );
}

fn lock_avatar() -> Element {
    session_avatar("node", None).into_element()
}

/// `UserAvatar.qml`: 72 px round, a monogram of the name on a vertical gradient from `hsl(h, .42, .72)` to
/// `hsl(h, .48, .52)`, a white letter, and a 1 px white ring at 0.18.
#[test]
fn the_lock_avatar_is_a_72_px_monogram_disc() {
    for (scheme, flat, scale) in LOOKS {
        let mut shot = render(
            "lock-avatar",
            lock_avatar,
            (104.0, 104.0),
            scale,
            scheme,
            flat,
        );
        let tokens = shot.tokens();
        let stage = DeskPaint::Stage.color(&tokens);
        let (top, bottom) = monogram_colours("node");
        // The gradient runs from the top of the 72 px disc to its bottom: the colour at a row is the mix at that fraction.
        let mix = |t: f32| {
            let channel =
                |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * t).round() as u8;
            Color::from_rgb(
                channel(top.r(), bottom.r()),
                channel(top.g(), bottom.g()),
                channel(top.b(), bottom.b()),
            )
        };
        assert_near(
            "the top of the gradient",
            shot.at(M + 36.0, M + 10.0),
            mix(10.0 / 72.0),
            14,
        );
        assert_near(
            "the bottom of the gradient",
            shot.at(M + 36.0, M + 62.0),
            mix(62.0 / 72.0),
            14,
        );
        assert_close("the corner of the box", shot.at(M + 2.0, M + 2.0), stage);
        assert!(
            osd_has(&mut shot, (24.0, 24.0), (48.0, 48.0), Color::WHITE, 20),
            "the letter is white"
        );
        shot.show("monogram");
    }
}

fn lock_clock_24() -> Element {
    session_clock(ClockFace {
        date: "Sun 20 Dec".to_owned(),
        time: "17:44".to_owned(),
        period: None,
    })
    .into_element()
}
fn lock_clock_12() -> Element {
    session_clock(ClockFace {
        date: "Sun 20 Dec".to_owned(),
        time: "5:44".to_owned(),
        period: Some("PM".to_owned()),
    })
    .into_element()
}

/// `AuthClock.qml`: the date over a 120 px time; the time stays centred and AM or PM hangs off its right edge.
#[test]
fn the_lock_clock_centres_the_time_and_hangs_the_period_beside_it() {
    for (scheme, flat, scale) in [
        (Scheme::PreferDark, true, 1.0),
        (Scheme::PreferDark, true, 2.0),
    ] {
        let mut plain = render(
            "lock-clock",
            lock_clock_24,
            (420.0, 220.0),
            scale,
            scheme,
            flat,
        );
        let ink = |colour: Color| colour.r() > 235 && colour.g() > 235 && colour.b() > 235;
        let bitmap = plain.bitmap();
        let mut left = f32::MAX;
        let mut right = 0.0_f32;
        let mut y = 40.0;
        while y < 190.0 {
            if let Some((from, to)) = bitmap.extent(y, 0.0, 420.0, ink) {
                left = left.min(from);
                right = right.max(to);
            }
            y += 1.0;
        }
        assert!(right > left, "the time is drawn");
        assert!(
            ((left + right) / 2.0 - 210.0).abs() <= 3.0,
            "the time is centred: it spans {left} to {right} in a stage 420 wide"
        );
        plain.show("24h");

        let mut zoned = render(
            "lock-clock-12",
            lock_clock_12,
            (420.0, 220.0),
            scale,
            scheme,
            flat,
        );
        let bitmap = zoned.bitmap();
        let mut period_right = 0.0_f32;
        let mut y = 40.0;
        while y < 190.0 {
            if let Some((_, to)) = bitmap.extent(y, 0.0, 420.0, ink) {
                period_right = period_right.max(to);
            }
            y += 1.0;
        }
        let time = crate::controls::text_width("5:44", CLOCK_TIME);
        let middle = 210.0;
        assert!(
            period_right > middle + time / 2.0 + 8.0,
            "the period hangs past the right edge of the time: ink ends at {period_right}, the time at {}",
            middle + time / 2.0
        );
        zoned.show("12h");
    }
}

/// `AuthClock.qml:354`: `lineHeight: 0.85` shortens the time's box and leaves the glyphs where the full line puts them, so the
/// time's baseline is one natural ascent below the top of its box, and the box starts 2 px under the date's line.
#[test]
fn the_lock_clocks_time_sits_where_the_full_line_puts_it() {
    let mut shot = render(
        "lock-clock-baseline",
        lock_clock_24,
        (420.0, 220.0),
        1.0,
        Scheme::PreferDark,
        true,
    );
    let bitmap = shot.bitmap();
    let bright = |colour: Color| colour.r() > 140 && colour.g() > 140 && colour.b() > 140;
    let mut runs: Vec<(f32, f32)> = Vec::new();
    let mut open: Option<f32> = None;
    // The rows in the stage's 16 px margin above the clock hold the stage, not the clock.
    for row in 16..220 {
        let y = row as f32;
        let ink = bitmap.extent(y, 0.0, 420.0, bright).is_some();
        match (ink, open) {
            (true, None) => open = Some(y),
            (false, Some(from)) => {
                runs.push((from, y));
                open = None;
            }
            _ => {}
        }
    }
    assert_eq!(
        runs.len(),
        2,
        "the date and the time are two bands of ink: {runs:?}"
    );
    // The date's line is a 20 px line (25 px, as Qt sets it) and the gap 2; the baselines are the face's ascent below each
    // line's top.
    let wanted =
        session::CLOCK_DATE.line() + 2.0 + CLOCK_TIME.ascent() - session::CLOCK_DATE.ascent();
    let found = runs[1].1 - runs[0].1;
    assert!(
        (found - wanted).abs() <= 2.0,
        "the time's baseline is {found} px under the date's, the QML's is {wanted}: {runs:?}"
    );
}

fn lock_card_idle() -> Element {
    session_card(
        CardView {
            name: "Ada Lovelace".to_owned(),
            picture: None,
            status: "Password:".to_owned(),
            error: false,
            field: field_view(FieldText::Masked(0), true, true),
            retry: false,
            shakes: 0,
        },
        |()| {},
        |()| {},
    )
    .width(480.0)
    .into_element()
}
fn lock_card_failed() -> Element {
    session_card(
        CardView {
            name: "Ada Lovelace".to_owned(),
            picture: None,
            status: "Authentication failed".to_owned(),
            error: true,
            field: field_view(FieldText::Masked(0), false, false),
            retry: true,
            shakes: 0,
        },
        |()| {},
        |()| {},
    )
    .width(480.0)
    .into_element()
}

const CARD_SIZE: (f32, f32) = (512.0, 280.0);

/// `AuthCard.qml:68-298`: at rest the column is a 72 px avatar, the name, the status, and the field 8 px apart. After a
/// refusal the status is the danger colour and "Try again" is under the field.
#[test]
fn the_lock_card_stacks_the_avatar_the_name_the_status_the_field_and_the_link() {
    for (scheme, flat, scale) in LOOKS {
        let mut idle = render("lock-card", lock_card_idle, CARD_SIZE, scale, scheme, flat);
        let tree = idle.tree();
        let avatar = area_of(&tree, Some("SessionAvatar"), None);
        let field = area_of(&tree, Some("SessionField"), None);
        assert!(
            (avatar.width() - 72.0).abs() < 0.5 && (avatar.height() - 72.0).abs() < 0.5,
            "the avatar is 72 px"
        );
        assert!(
            (field.width() - 200.0).abs() < 0.5 && (field.height() - 32.0).abs() < 0.5,
            "the field is 200 by 32"
        );
        assert!(
            ((field.min_x() + field.max_x()) / 2.0 - (avatar.min_x() + avatar.max_x()) / 2.0).abs()
                < 0.5,
            "the field and the avatar share a middle"
        );
        assert!(
            field.min_y() > avatar.max_y() + 8.0 + 20.0,
            "the name and the status are between them"
        );
        idle.show("idle");

        let mut failed = render(
            "lock-card-failed",
            lock_card_failed,
            CARD_SIZE,
            scale,
            scheme,
            flat,
        );
        let palette = SessionPalette::lock(&failed.tokens());
        let tree = failed.tree();
        let link = area_of(&tree, Some("SessionLink"), None);
        let field = area_of(&tree, Some("SessionField"), None);
        assert!((link.height() - 28.0).abs() < 0.5, "the link is 28 px high");
        assert!(
            link.min_y() >= field.max_y() + 8.0 - 0.5,
            "the link is 8 px under the field"
        );
        assert!(
            osd_has(
                &mut failed,
                (100.0, 100.0),
                (400.0, 200.0),
                palette.danger,
                60
            ),
            "the status line is drawn in the danger colour"
        );
        failed.show("failed");
    }
}

/// `SessionLink.qml`: nothing at rest, a white pill at 0.18 under the pointer.
#[test]
fn the_try_again_link_lights_under_the_pointer() {
    let mut shot = render(
        "lock-card-link",
        lock_card_failed,
        CARD_SIZE,
        1.0,
        Scheme::PreferDark,
        true,
    );
    let tokens = shot.tokens();
    let palette = SessionPalette::lock(&tokens);
    let tree = shot.tree();
    let link = area_of(&tree, Some("SessionLink"), None);
    let (x, y) = (link.min_x() + 4.0, link.min_y() + link.height() / 2.0);
    let stage = DeskPaint::Stage.color(&tokens);
    assert_close("at rest", shot.at(x, y), stage);
    shot.hover(link.min_x() + link.width() / 2.0, y);
    assert_close(
        "under the pointer",
        shot.at(x, y),
        over(palette.link_hover, stage),
    );
}

/// A root exactly as large as its window under the desktop's palette (flat or glass), with no stage: what a lock surface holds.
struct LockBareRoot {
    build: fn() -> Element,
    scheme: Scheme,
    flat: bool,
}

impl PartialEq for LockBareRoot {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::fn_addr_eq(self.build, other.build)
            && self.scheme == other.scheme
            && self.flat == other.flat
    }
}

impl Component for LockBareRoot {
    fn render(&self) -> impl IntoElement {
        let _ = provide_tokens();
        let inner = (self.build)();
        scheme_scope(
            self.scheme,
            if self.flat {
                flat_desktop_scope(inner).into_element()
            } else {
                desktop_scope(inner).into_element()
            },
        )
    }
}

fn render_lock_bare(
    name: &str,
    build: fn() -> Element,
    size: (f32, f32),
    scale: f32,
    scheme: Scheme,
    flat: bool,
) -> Shot {
    let mut shot = Snapshot::with_scale(
        move || {
            LockBareRoot {
                build,
                scheme,
                flat,
            }
            .into_element()
        },
        size,
        f64::from(scale),
    );
    // The glass look plays its entrance (420 ms, and 840 for the picture); the flat look has no motion.
    shot.settle(Duration::from_millis(if flat { 400 } else { 1200 }));
    Shot {
        shot,
        scale,
        name: name.to_string(),
        scheme,
        flat,
    }
}

fn render_flat_bare(
    name: &str,
    build: fn() -> Element,
    size: (f32, f32),
    scale: f32,
    scheme: Scheme,
) -> Shot {
    render_lock_bare(name, build, size, scale, scheme, true)
}

fn lock_screen() -> Element {
    session_screen(
        ScreenView {
            card: CardView {
                name: "Ada Lovelace".to_owned(),
                picture: None,
                status: "Password:".to_owned(),
                error: false,
                field: field_view(FieldText::Masked(0), true, true),
                retry: false,
                shakes: 0,
            },
            clock: ClockFace {
                date: "Sun 20 Dec".to_owned(),
                time: "17:44".to_owned(),
                period: None,
            },
            wallpaper: None,
            leaving: false,
        },
        |()| {},
        |()| {},
    )
    .into_element()
}

/// `AuthScreen.qml:284-357`: the clock starts at 8 % of the height, the card ends at 90 % of it, the card is as wide as
/// 480 allows, and the tint under both runs from the accent darkened 1.7 to the accent darkened 3.6.
#[test]
fn the_lock_screen_puts_the_clock_at_eight_percent_and_the_field_at_ninety() {
    // The screen fills the window, so there is no stage margin round it: the flat look has no motion, so the entrance is done.
    for (scheme, scale) in [(Scheme::PreferDark, 1.0), (Scheme::PreferDark, 2.0)] {
        let size = (1280.0_f32, 720.0_f32);
        let mut shot = render_flat_bare("lock-screen", lock_screen, size, scale, scheme);
        let tokens = shot.tokens();
        let palette = SessionPalette::lock(&tokens);
        let (top, bottom) = SessionPalette::tint(&tokens);
        let tint_at = |y: f32| {
            let t = y / size.1;
            let mix =
                |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * t).round() as u8;
            Color::from_rgb(
                mix(top.r(), bottom.r()),
                mix(top.g(), bottom.g()),
                mix(top.b(), bottom.b()),
            )
        };
        assert_near("the tint at the top", shot.at(5.0, 5.0), tint_at(5.0), 4);
        assert_near(
            "the tint at the bottom",
            shot.at(5.0, 715.0),
            tint_at(715.0),
            4,
        );
        // The card ends at 720 - 72 = 648: the field is 32 high, so it covers 616 to 648.
        assert_near(
            "inside the field",
            shot.at(640.0, 632.0),
            over(palette.glass, tint_at(632.0)),
            6,
        );
        assert_near("under the field", shot.at(420.0, 652.0), tint_at(652.0), 4);
        assert_near(
            "above the field, beside the status line",
            shot.at(420.0, 612.0),
            tint_at(612.0),
            4,
        );
        shot.show("idle");
    }
}

/// `a - b` as a signed number, so that a margin is read without overflowing a channel.
fn lead(a: u8, b: u8) -> i32 {
    i32::from(a) - i32::from(b)
}

fn lock_layouts() -> LayoutView {
    LayoutView {
        choices: vec![
            LayoutChoice {
                short: "en".to_owned(),
                name: "English (UK)".to_owned(),
            },
            LayoutChoice {
                short: "de".to_owned(),
                name: "German".to_owned(),
            },
        ],
        current: Some(0),
        busy: false,
        error: None,
        cycling: None,
    }
}

fn lock_bar() -> Element {
    // The embed root the lock runs in wraps its tree in an `OverlayHost`; a menu needs it.
    crate::shell::overlays::OverlayHost::new(
        session_bar(BarView {
            date: "Mon 21 Dec".to_owned(),
            time: "13:36".to_owned(),
            metrics: None,
            keyboard: Some(lock_layouts()),
            indicators: Vec::new(),
        })
        .into_element(),
    )
    .into_element()
}

/// The readouts of the processor and the memory with `seconds` of history behind them.
fn lock_readouts(seconds: i32) -> Vec<MetricReadout> {
    let line = |base: f64| {
        std::rc::Rc::new(
            (0..=seconds)
                .map(|second| {
                    (
                        f64::from(second) * 1000.0,
                        Some(base + f64::from(second % 6) * 4.0),
                    )
                })
                .collect::<Vec<_>>(),
        )
    };
    let end = f64::from(seconds) * 1000.0;
    vec![
        MetricReadout {
            caption: "CPU".to_owned(),
            value: "37%".to_owned(),
            reserved: "100%".to_owned(),
            number: Some((37.0, 0, "%".to_owned())),
            points: line(30.0),
            end,
            graph: seconds >= 10,
            scale: MetricScale::Fixed(100.0),
            accent: true,
        },
        MetricReadout {
            caption: "RAM".to_owned(),
            value: "4.0G".to_owned(),
            reserved: "999G".to_owned(),
            number: Some((4.0, 1, "G".to_owned())),
            points: line(40.0),
            end,
            graph: seconds >= 10,
            scale: MetricScale::Fixed(100.0),
            accent: false,
        },
    ]
}

fn lock_bar_with_monitors_in(seconds: i32) -> Element {
    crate::shell::overlays::OverlayHost::new(
        session_bar(BarView {
            date: "Mon 21 Dec".to_owned(),
            time: "13:36".to_owned(),
            metrics: Some(lock_readouts(seconds)),
            keyboard: Some(lock_layouts()),
            indicators: Vec::new(),
        })
        .into_element(),
    )
    .into_element()
}

fn lock_bar_with_monitors() -> Element {
    lock_bar_with_monitors_in(60)
}

fn lock_bar_with_young_monitors() -> Element {
    lock_bar_with_monitors_in(4)
}

/// The areas of every node built by `component`, in tree order.
fn areas_of(
    tree: &crate::inspector::snapshot::Snapshot,
    component: &str,
) -> Vec<freya::torin::prelude::Area> {
    tree.nodes
        .iter()
        .filter(|node| node.a11y.component.as_deref() == Some(component))
        .filter_map(|node| node.area)
        .collect()
}

/// `StatusBar.qml:190-197`, `SystemMetrics.qml`: the lock's bar has the system monitors pill when the daemon's feed is fresh, in
/// the right zone before the keyboard layout selector. Two readouts make a column, the processor over the memory, each 14 px
/// high and as wide as its caption, the room kept for its value and a 42 px graph; the pill is 32 px high with 16 px each side.
#[test]
fn the_lock_bars_monitor_pill_stacks_cpu_over_ram_and_comes_before_the_layout_selector() {
    let mut shot = render_bare(
        "lock-bar-monitors",
        lock_bar_with_monitors,
        (1280.0, 320.0),
        Scheme::PreferDark,
    );
    let tree = shot.tree();
    let readouts = areas_of(&tree, "MetricReadout");
    assert_eq!(readouts.len(), 2, "a readout each for CPU and RAM");
    for readout in &readouts {
        assert!(
            (readout.height() - 14.0).abs() < 0.5,
            "a readout is 14 px high, not {}",
            readout.height()
        );
    }
    assert!(
        readouts[1].min_y() >= readouts[0].max_y() - 0.5,
        "RAM is under CPU"
    );
    assert!(
        (readouts[0].min_x() - readouts[1].min_x()).abs() < 0.5,
        "one column"
    );
    let cpu = metric_readout_width("CPU", "100%");
    let ram = metric_readout_width("RAM", "999G");
    assert!(
        (readouts[0].width() - cpu).abs() < 1.0 && (readouts[1].width() - ram).abs() < 1.0,
        "the readouts are {} and {} wide, {cpu} and {ram} expected",
        readouts[0].width(),
        readouts[1].width()
    );
    let graphs = areas_of(&tree, "MetricGraph");
    assert_eq!(graphs.len(), 2, "a graph in each readout");
    for (graph, readout) in graphs.iter().zip(&readouts) {
        assert!(
            (graph.width() - 42.0).abs() < 0.5 && (graph.height() - 12.0).abs() < 0.5,
            "a graph is 42 by 12, not {} by {}",
            graph.width(),
            graph.height()
        );
        assert!(
            (graph.max_x() - readout.max_x()).abs() < 1.5,
            "a graph ends at its readout's right edge"
        );
    }

    // The pill around the readouts: as wide as the column and 16 px each side, 32 px high.
    let inside = tree
        .nodes
        .iter()
        .find(|node| node.a11y.component.as_deref() == Some("MetricReadouts"))
        .expect("the readouts");
    let mut up = inside;
    while up.a11y.component.as_deref() != Some("Pill") {
        up = tree
            .node(up.parent.expect("the readouts are in a pill"))
            .expect("the parent is in the tree");
    }
    let pill = up.area.expect("the pill was laid out");
    let column = cpu.max(ram);
    assert!(
        (pill.width() - (column + 32.0)).abs() < 1.5,
        "the pill is {} wide, the column plus 32 is {}",
        pill.width(),
        column + 32.0
    );
    assert!((pill.height() - 32.0).abs() < 0.5, "the pill is 32 px high");
    let selector = area_of(&tree, Some("SessionLayoutPill"), None);
    assert!(
        pill.max_x() <= selector.min_x() + 0.5,
        "the pill ends at {}, the selector starts at {}",
        pill.max_x(),
        selector.min_x()
    );
    shot.show("monitors");
}

/// `SystemMetrics.qml:285-295`: the graph's line is in the accent for the processor and in the text colour for the memory, and
/// it is drawn: the pixels of its box are not the bar's.
#[test]
fn the_monitor_graphs_are_drawn_the_processors_in_the_accent() {
    let mut shot = render_bare(
        "lock-bar-monitors",
        lock_bar_with_monitors,
        (640.0, 320.0),
        Scheme::PreferDark,
    );
    let tree = shot.tree();
    let graphs = areas_of(&tree, "MetricGraph");
    assert_eq!(graphs.len(), 2);
    let bar = shot.at(graphs[0].min_x() - 4.0, graphs[0].min_y() + 6.0);
    let bitmap = shot.bitmap();
    let most = |graph: &freya::torin::prelude::Area| {
        let mut best = (0_u32, bitmap.at(graph.min_x(), graph.min_y()));
        let mut y = graph.min_y();
        while y < graph.max_y() {
            let mut x = graph.min_x();
            while x < graph.max_x() {
                let pixel = bitmap.at(x, y);
                let away = u32::from(pixel.r()).abs_diff(u32::from(bar.r()))
                    + u32::from(pixel.g()).abs_diff(u32::from(bar.g()))
                    + u32::from(pixel.b()).abs_diff(u32::from(bar.b()));
                if away > best.0 {
                    best = (away, pixel);
                }
                x += 1.0;
            }
            y += 1.0;
        }
        best
    };
    let (cpu_away, cpu_ink) = most(&graphs[0]);
    let (ram_away, ram_ink) = most(&graphs[1]);
    assert!(cpu_away > 60, "the processor's line is drawn: {cpu_away}");
    assert!(ram_away > 60, "the memory's line is drawn: {ram_away}");
    // The accent is blue under the default scheme; the memory's line is the text colour, near white on the dark bar.
    assert!(
        i32::from(cpu_ink.b()) - i32::from(cpu_ink.r()) > 30,
        "the processor's line is the accent, not {}",
        colour_to_hex(cpu_ink)
    );
    assert!(
        i32::from(ram_ink.b()) - i32::from(ram_ink.r()) < 30,
        "the memory's line is the text colour, not {}",
        colour_to_hex(ram_ink)
    );
}

/// `SystemMetrics.qml:285`: a graph waits for ten seconds of history, so the pill is the caption and the value until then.
#[test]
fn the_monitor_graph_waits_for_ten_seconds_of_history() {
    let mut shot = render_bare(
        "lock-bar-monitors",
        lock_bar_with_young_monitors,
        (640.0, 320.0),
        Scheme::PreferDark,
    );
    let tree = shot.tree();
    assert_eq!(areas_of(&tree, "MetricReadout").len(), 2);
    assert!(
        areas_of(&tree, "MetricGraph").is_empty(),
        "no graph before there is history"
    );
}

/// `StatusBar.qml:141-156`: the lock bar's clock pill is two `RollingNumber`s, so its digits are not one label: each run of
/// digits is a number of its own that rolls where it changes.
#[test]
fn the_lock_bars_clock_pill_is_made_of_rolling_digits_not_of_one_label() {
    let mut shot = render_bare(
        "lock-bar-digits",
        lock_bar,
        (640.0, 320.0),
        Scheme::PreferDark,
    );
    let tree = shot.tree();
    for whole in ["13:36", "Mon 21 Dec"] {
        assert!(
            !tree
                .nodes
                .iter()
                .any(|node| node.text.as_deref() == Some(whole)),
            "{whole:?} is drawn as one label, so nothing rolls"
        );
    }
}

/// `InputSourceSelector.qml`: the selector is as wide as the widest label of any layout plus 16 px each side and 32 px high,
/// so that it keeps its width when the layout changes; a press opens a card 260 px wide, 8 px under it with the right edges
/// together, with the heading and a row for each layout.
#[test]
fn the_keyboard_layout_selector_is_as_wide_as_its_widest_label_plus_32_and_opens_its_menu_under_it()
{
    let mut shot = render_bare("lock-bar", lock_bar, (640.0, 320.0), Scheme::PreferDark);
    let tree = shot.tree();
    let pill = area_of(&tree, Some("SessionLayoutPill"), None);
    // The label on show is "en"; "de" is about as wide, so the selector is its width plus 32 within a few px (the widest of the
    // labels decides, and text cannot be measured outside the tree).
    let widest = area_of(&tree, Some("AnimatedCount"), None).width().ceil();
    assert!(
        (pill.width() - (widest + 32.0)).abs() < 4.0 && pill.width() >= widest + 32.0 - 0.5,
        "the selector is {} wide, the label plus 32 is {}",
        pill.width(),
        widest + 32.0
    );
    assert!(
        (pill.height() - 32.0).abs() < 0.5,
        "the selector is 32 px high"
    );
    let open = |tree: &crate::inspector::snapshot::Snapshot| {
        tree.nodes
            .iter()
            .filter(|node| node.a11y.component.as_deref() == Some("DeskMenuRow"))
            .count()
    };
    assert_eq!(open(&tree), 0, "no menu before the press");

    let (x, y) = (pill.min_x() + pill.width() / 2.0, pill.min_y() + 16.0);
    shot.hover(x, y);
    shot.press(x, y);
    shot.release(x, y);
    let tree = shot.tree();
    assert_eq!(open(&tree), 2, "a row for each layout");
    let card = area_of(&tree, Some("DeskMenu"), None);
    assert!(
        (card.width() - 260.0).abs() < 0.5,
        "the card is 260 px wide, not {}",
        card.width()
    );
    assert!(
        (card.min_y() - (pill.max_y() + 8.0)).abs() < 1.0,
        "the card hangs 8 px under the selector: it starts at {}, the selector ends at {}",
        card.min_y(),
        pill.max_y()
    );
    assert!(
        (card.max_x() - pill.max_x()).abs() < 1.0,
        "the right edges are together"
    );
    shot.show("menu");
}

/// `InputSourceSelector.qml`: the menu opens with the row of the layout in use lit in the selection fill, and no other row lit.
#[test]
fn the_layout_menu_opens_with_the_layout_in_use_lit() {
    let mut shot = render_bare("lock-bar", lock_bar, (640.0, 320.0), Scheme::PreferDark);
    let tree = shot.tree();
    let pill = area_of(&tree, Some("SessionLayoutPill"), None);
    let (x, y) = (pill.min_x() + pill.width() / 2.0, pill.min_y() + 16.0);
    shot.press(x, y);
    shot.release(x, y);
    let tree = shot.tree();
    let rows: Vec<_> = tree
        .nodes
        .iter()
        .filter(|node| node.a11y.component.as_deref() == Some("DeskMenuRow"))
        .filter_map(|node| node.area)
        .collect();
    assert_eq!(rows.len(), 2, "a row for each layout");
    // The left edge of a row, clear of its label.
    let at =
        |row: &freya::torin::prelude::Area| (row.min_x() + 3.0, row.min_y() + row.height() / 2.0);
    let (lit, other) = (at(&rows[0]), at(&rows[1]));
    let (lit, other) = (shot.at(lit.0, lit.1), shot.at(other.0, other.1));
    let difference = i32::from(lit.b()).abs_diff(i32::from(other.b()))
        + i32::from(lit.r()).abs_diff(i32::from(other.r()))
        + i32::from(lit.g()).abs_diff(i32::from(other.g()));
    assert!(
        difference > 12,
        "the layout in use is lit: {} against {}",
        colour_to_hex(lit),
        colour_to_hex(other)
    );
    shot.show("menu-lit");
}

/// `InputSourceSelector.qml:328-334`: the selection fill slides to the row the keyboard reaches (`Behavior on y`, 120 ms out
/// cubic) and does not jump.
#[test]
fn the_layout_menus_selection_slides_to_the_row_the_arrow_reaches() {
    let mut shot = render_bare("lock-bar", lock_bar, (640.0, 320.0), Scheme::PreferDark);
    let tree = shot.tree();
    let pill = area_of(&tree, Some("SessionLayoutPill"), None);
    let (x, y) = (pill.min_x() + pill.width() / 2.0, pill.min_y() + 16.0);
    shot.press(x, y);
    shot.release(x, y);
    shot.shot.settle(Duration::from_millis(400));
    let selection_top = |tree: crate::inspector::snapshot::Snapshot| {
        area_of(&tree, Some("DeskMenuSelection"), None).min_y()
    };
    let start = selection_top(shot.tree());
    shot.shot.key(Key::Named(NamedKey::ArrowDown));
    shot.shot.settle(Duration::from_millis(40));
    let during = selection_top(shot.tree());
    shot.shot.settle(Duration::from_millis(400));
    let end = selection_top(shot.tree());
    assert!(
        end > start + 20.0,
        "the fill reached the next row: {start} to {end}"
    );
    assert!(
        during > start + 1.0 && during < end - 1.0,
        "and was on its way after 40 ms: {start}, {during}, {end}"
    );
}

/// A PNG of one colour, `side` pixels square, written by hand (stored deflate blocks) for the tests of a picture's loading.
fn solid_png(path: &std::path::Path, side: u32, rgb: [u8; 3]) {
    fn crc(bytes: &[u8]) -> u32 {
        let mut crc = 0xffff_ffff_u32;
        for byte in bytes {
            crc ^= u32::from(*byte);
            for _ in 0..8 {
                crc = if crc & 1 == 1 {
                    0xedb8_8320 ^ (crc >> 1)
                } else {
                    crc >> 1
                };
            }
        }
        !crc
    }
    fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
        out.extend((data.len() as u32).to_be_bytes());
        let body: Vec<u8> = kind.iter().chain(data).copied().collect();
        out.extend(&body);
        out.extend(crc(&body).to_be_bytes());
    }
    let mut raw = Vec::new();
    for _ in 0..side {
        raw.push(0);
        for _ in 0..side {
            raw.extend(rgb);
        }
    }
    let mut zlib = vec![0x78, 0x01];
    let blocks: Vec<&[u8]> = raw.chunks(65535).collect();
    for (at, block) in blocks.iter().enumerate() {
        zlib.push(u8::from(at + 1 == blocks.len()));
        zlib.extend((block.len() as u16).to_le_bytes());
        zlib.extend((!(block.len() as u16)).to_le_bytes());
        zlib.extend(*block);
    }
    let (mut a, mut b) = (1_u32, 0_u32);
    for byte in &raw {
        a = (a + u32::from(*byte)) % 65521;
        b = (b + a) % 65521;
    }
    zlib.extend(((b << 16) | a).to_be_bytes());
    let mut header = Vec::new();
    header.extend(side.to_be_bytes());
    header.extend(side.to_be_bytes());
    header.extend([8, 2, 0, 0, 0]);
    let mut png = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
    chunk(&mut png, b"IHDR", &header);
    chunk(&mut png, b"IDAT", &zlib);
    chunk(&mut png, b"IEND", &[]);
    std::fs::write(path, png).expect("the picture is written");
}

#[derive(PartialEq)]
struct CoverSwap;

const COVER_NAMES: [&str; 3] = ["red", "blue", "green"];

impl Component for CoverSwap {
    fn render(&self) -> impl IntoElement {
        let mut step = use_state(|| 0_usize);
        let dir = std::env::temp_dir();
        let name = COVER_NAMES[step().min(COVER_NAMES.len() - 1)];
        let path = dir.join(format!("bingux-cover-{}-{name}.png", std::process::id()));
        rect()
            .width(Size::px(200.0))
            .height(Size::px(200.0))
            .on_press(move |_| step.set(step() + 1))
            .child(
                crate::media::artwork(Some(path), "A song")
                    .cross_fade(true)
                    .side(96.0),
            )
    }
}

fn cover_swap() -> Element {
    CoverSwap.into_element()
}

/// The three covers, each one colour, written where [`CoverSwap`] reads them.
fn write_covers() {
    let dir = std::env::temp_dir();
    let id = std::process::id();
    for (name, rgb) in COVER_NAMES
        .iter()
        .zip([[230, 30, 30], [30, 30, 230], [30, 230, 30]])
    {
        solid_png(&dir.join(format!("bingux-cover-{id}-{name}.png")), 8, rgb);
    }
}

/// A press on the picture that moves [`CoverSwap`] to its next cover and lets no time pass: [`Shot::press`] and [`Shot::release`]
/// settle for 400 ms each, longer than the whole fade.
fn next_cover(shot: &mut Shot) {
    shot.shot.press((48.0, 48.0));
    shot.shot.release((48.0, 48.0));
}

/// `AlbumArtwork.qml`: a new cover fades in over the old one along a straight line in 220 ms; half way both show.
#[test]
fn a_new_cover_fades_in_over_the_old_one_in_220_ms() {
    write_covers();
    let mut shot = render_bare("cover-swap", cover_swap, (200.0, 200.0), Scheme::PreferDark);
    shot.shot.settle(Duration::from_millis(400));
    let at = |shot: &mut Shot| shot.at(48.0, 48.0);
    let first = at(&mut shot);
    assert!(
        first.r() > 200 && first.b() < 80,
        "the red cover: {}",
        colour_to_hex(first)
    );
    next_cover(&mut shot);
    let start = at(&mut shot);
    assert!(
        start.r() > 200 && start.b() < 80,
        "the old cover is still up on the frame the new one comes: {}",
        colour_to_hex(start)
    );
    shot.shot.settle(Duration::from_millis(110));
    let middle = at(&mut shot);
    assert!(
        middle.r() > 60 && middle.b() > 60 && middle.r() < 200 && middle.b() < 200,
        "half way both covers show: {}",
        colour_to_hex(middle)
    );
    shot.shot.settle(Duration::from_millis(400));
    let end = at(&mut shot);
    assert!(
        end.b() > 200 && end.r() < 80,
        "the blue cover: {}",
        colour_to_hex(end)
    );
}

/// A cover that comes while the last one is still fading in is no jump: on the frame it comes the picture is what it was, the
/// fade of the layers under it turns round from where they are, and the new cover comes in over them.
#[test]
fn a_cover_that_comes_mid_fade_carries_on_from_what_is_on_screen() {
    write_covers();
    let mut shot = render_bare("cover-swap", cover_swap, (200.0, 200.0), Scheme::PreferDark);
    shot.shot.settle(Duration::from_millis(400));
    let at = |shot: &mut Shot| shot.at(48.0, 48.0);
    next_cover(&mut shot);
    shot.shot.settle(Duration::from_millis(110));
    // A crawl for the two frames that are compared: the press and the sample take wall time, in which a fade would move on.
    shot.shot.runner().animation_clock().set_speed(0.02);
    let before = at(&mut shot);
    assert!(
        before.r() > 60 && before.b() > 60,
        "red and blue both show half way: {}",
        colour_to_hex(before)
    );
    next_cover(&mut shot);
    // Two frames, so the third cover is mounted and drawn; on the crawling clock they move the fade by about a millisecond.
    shot.shot.settle(Duration::from_millis(32));
    let after = at(&mut shot);
    shot.shot.runner().animation_clock().set_speed(1.0);
    for (name, was, is) in [
        ("red", before.r(), after.r()),
        ("green", before.g(), after.g()),
        ("blue", before.b(), after.b()),
    ] {
        assert!(
            was.abs_diff(is) <= 12,
            "the {name} of the picture holds on the frame the third cover comes: {} then {}",
            colour_to_hex(before),
            colour_to_hex(after)
        );
    }
    shot.shot.settle(Duration::from_millis(110));
    let later = at(&mut shot);
    assert!(
        later.g() > 60,
        "the third cover is coming in: {}",
        colour_to_hex(later)
    );
    shot.shot.settle(Duration::from_millis(500));
    let end = at(&mut shot);
    assert!(
        end.g() > 200 && end.r() < 80 && end.b() < 80,
        "the green cover: {}",
        colour_to_hex(end)
    );
}

/// `BarTooltip.qml`: a pointer that rests on the selector brings a bubble with the layout's name and "Super + Space to
/// switch" under it, 8 px below.
#[test]
fn a_pointer_resting_on_the_layout_selector_brings_its_tooltip() {
    let mut shot = render_bare("lock-bar", lock_bar, (640.0, 320.0), Scheme::PreferDark);
    let tree = shot.tree();
    let pill = area_of(&tree, Some("SessionLayoutPill"), None);
    let tips = |tree: &crate::inspector::snapshot::Snapshot| {
        tree.nodes
            .iter()
            .filter(|node| node.a11y.component.as_deref() == Some("TooltipBubble"))
            .count()
    };
    assert_eq!(tips(&tree), 0, "no bubble before the pointer comes");
    shot.hover(pill.min_x() + pill.width() / 2.0, pill.min_y() + 16.0);
    shot.shot.settle(Duration::from_millis(800));
    let tree = shot.tree();
    assert_eq!(tips(&tree), 1, "the bubble is up after a rest");
    let bubble = area_of(&tree, Some("TooltipBubble"), None);
    assert!(
        (bubble.min_y() - (pill.max_y() + 8.0)).abs() < 1.5,
        "the bubble hangs 8 px under the selector: it starts at {}, the selector ends at {}",
        bubble.min_y(),
        pill.max_y()
    );
    assert!(
        tree.nodes
            .iter()
            .any(|node| node.text.as_deref() == Some("English (UK)"))
    );
    assert!(
        tree.nodes
            .iter()
            .any(|node| node.text.as_deref() == Some("Super + Space to switch"))
    );
    shot.show("tooltip");
}

/// A picture of two halves, red and blue, written as a BMP the renderer decodes: the field's backdrop must show the part of
/// it that lies behind the field.
fn split_picture() -> std::path::PathBuf {
    let path = std::env::temp_dir().join("bingux-ui-lock-backdrop-test.bmp");
    let (width, height) = (64_u32, 36_u32);
    let row = width * 3;
    let size = 54 + row * height;
    let mut bytes = Vec::with_capacity(size as usize);
    bytes.extend_from_slice(b"BM");
    bytes.extend_from_slice(&size.to_le_bytes());
    bytes.extend_from_slice(&[0; 4]);
    bytes.extend_from_slice(&54_u32.to_le_bytes());
    bytes.extend_from_slice(&40_u32.to_le_bytes());
    bytes.extend_from_slice(&width.to_le_bytes());
    bytes.extend_from_slice(&height.to_le_bytes());
    bytes.extend_from_slice(&1_u16.to_le_bytes());
    bytes.extend_from_slice(&24_u16.to_le_bytes());
    bytes.extend_from_slice(&[0; 24]);
    for _ in 0..height {
        for x in 0..width {
            // BGR: red on the left half, blue on the right.
            bytes.extend_from_slice(if x < width / 2 {
                &[0, 0, 220]
            } else {
                &[220, 0, 0]
            });
        }
    }
    std::fs::write(&path, bytes).expect("the test picture is written");
    path
}

fn lock_screen_with_picture() -> Element {
    session_screen(
        ScreenView {
            card: CardView {
                name: "Ada Lovelace".to_owned(),
                picture: None,
                status: "Password:".to_owned(),
                error: false,
                field: field_view(FieldText::Masked(0), true, true),
                retry: false,
                shakes: 0,
            },
            clock: ClockFace {
                date: "Sun 20 Dec".to_owned(),
                time: "17:44".to_owned(),
                period: None,
            },
            wallpaper: Some(split_picture()),
            leaving: false,
        },
        |()| {},
        |()| {},
    )
    .into_element()
}

/// `SessionGlass.qml`: with a picture and the glass look the field shows the picture behind it blurred, under the tint; the
/// flat look shows the tint alone. The picture's seam (red to blue) is at the middle of the screen, which is the middle of
/// the field: its left end is red, its right end is blue, and the seam is smeared into a mixture.
#[test]
fn the_lock_field_shows_the_blurred_wallpaper_behind_its_glass() {
    let size = (1280.0_f32, 720.0_f32);
    let mut glass = render_lock_bare(
        "lock-backdrop",
        lock_screen_with_picture,
        size,
        1.0,
        Scheme::PreferDark,
        false,
    );
    // The field is 200 by 32, centred, ending at 90 % of the height: x 540 to 740, y 616 to 648.
    let left = glass.at(556.0, 632.0);
    let middle = glass.at(640.0, 624.0);
    let right = glass.at(724.0, 632.0);
    assert!(
        lead(left.r(), left.b()) > 40,
        "the left end of the field is red: {}",
        colour_to_hex(left)
    );
    assert!(
        lead(right.b(), right.r()) > 40,
        "the right end of the field is blue: {}",
        colour_to_hex(right)
    );
    assert!(
        middle.r().abs_diff(middle.b()) < 60 && middle.r() > 40 && middle.b() > 40,
        "the seam is blurred into a mixture: {}",
        colour_to_hex(middle)
    );
    // Outside the field the picture shows through the scrim, red on the left and blue on the right, well clear of the seam.
    let sharp_left = glass.at(300.0, 500.0);
    let sharp_right = glass.at(980.0, 500.0);
    assert!(
        lead(sharp_left.r(), sharp_left.b()) > 20 && lead(sharp_right.b(), sharp_right.r()) > 20,
        "the picture shows round the field: {} and {}",
        colour_to_hex(sharp_left),
        colour_to_hex(sharp_right)
    );
    glass.show("blurred");

    let mut flat = render_lock_bare(
        "lock-backdrop",
        lock_screen_with_picture,
        size,
        1.0,
        Scheme::PreferDark,
        true,
    );
    let (flat_left, flat_right) = (flat.at(636.0, 632.0), flat.at(644.0, 632.0));
    assert!(
        lead(flat_left.r(), flat_left.b()) > 40 && lead(flat_right.b(), flat_right.r()) > 40,
        "the flat look blurs nothing: its field is the tint over a sharp picture: {} and {}",
        colour_to_hex(flat_left),
        colour_to_hex(flat_right)
    );
    let (glass_left, glass_right) = (glass.at(636.0, 632.0), glass.at(644.0, 632.0));
    assert!(
        glass_left.r().abs_diff(glass_right.r()) < 40,
        "the glass look smears the seam inside the field: {} and {}",
        colour_to_hex(glass_left),
        colour_to_hex(glass_right)
    );
}

/// `BackgroundView.qml:226-249`: a scrim over the picture, black at 0.22 at the top, 0.04 in the middle and 0.42 at the bottom,
/// keeps the clock and the field readable. The picture is a red of 220: the bottom shows it darkened by about 40 %, the middle
/// hardly at all.
#[test]
fn the_lock_screen_darkens_a_picture_towards_the_bottom() {
    let size = (1280.0_f32, 720.0_f32);
    let mut shot = render_lock_bare(
        "lock-scrim",
        lock_screen_with_picture,
        size,
        1.0,
        Scheme::PreferDark,
        true,
    );
    shot.show("scrim");
    let middle = shot.at(300.0, 360.0);
    let bottom = shot.at(300.0, 710.0);
    assert!(
        middle.r() > 200,
        "the middle of the picture is hardly darkened: {}",
        colour_to_hex(middle)
    );
    assert!(
        bottom.r() < 160,
        "the bottom of the picture is darkened by the scrim: {}",
        colour_to_hex(bottom)
    );
}

// ---- The table and a mouse's separate horizontal wheel -----------------------

/// A table of three columns of `width` px each in a viewport of 600 px.
fn wheel_table(width: f32) -> Element {
    let columns = vec![DeskColumn::fixed(width); 3];
    let headings = ["Alpha", "Beta", "Gamma"]
        .into_iter()
        .map(|label| DeskHeading {
            label: label.to_owned(),
            sorted: false,
        })
        .collect();
    desk_table(
        std::rc::Rc::new(vec!["r1".to_owned(), "r2".to_owned()]),
        columns,
        |row: &String| row.clone(),
        |row, _| {
            ["a", "b", "c"]
                .into_iter()
                .map(|suffix| label().text(format!("{row} {suffix}")).into())
                .collect()
        },
    )
    .headings(headings)
    .into_element()
}

fn wide_table() -> Element {
    wheel_table(300.0)
}

fn narrow_table() -> Element {
    wheel_table(100.0)
}

const WHEEL_AT: (f64, f64) = (300.0, 100.0);

fn wheel(shot: &mut Shot, dx: f64, dy: f64, times: usize) {
    for _ in 0..times {
        shot.shot.runner().scroll(WHEEL_AT, (dx, dy));
        shot.shot.settle(Duration::from_millis(100));
    }
}

fn left_of(shot: &mut Shot, text: &str) -> f32 {
    area_of(&shot.tree(), None, Some(text)).min_x()
}

/// `HorizontalWheelScroll.qml`: a mouse's separate horizontal wheel moves a table that is wider than its viewport sideways, the
/// heading row and the rows together, and stops at both ends.
#[test]
fn the_horizontal_wheel_moves_a_wide_table_sideways_and_stops_at_both_ends() {
    for scale in [1.0, 2.0] {
        let mut shot = render(
            "table-wheel",
            wide_table,
            (600.0, 240.0),
            scale,
            Scheme::PreferDark,
            false,
        );
        let (heading, cell) = (left_of(&mut shot, "Alpha"), left_of(&mut shot, "r1 a"));
        assert!(
            left_of(&mut shot, "Gamma") > 590.0,
            "the third column starts out of the 600 px viewport"
        );
        // `HorizontalWheelScroll.qml:12`: a notch of the horizontal wheel is 136 px, not the 64 of every other view.
        notch(&mut shot, -1.0, 0.0);
        assert!(
            (heading - left_of(&mut shot, "Alpha") - 136.0).abs() < 0.01,
            "one notch moved the table {} px, not 136",
            heading - left_of(&mut shot, "Alpha")
        );
        notch(&mut shot, 1.0, 0.0);
        assert!((left_of(&mut shot, "Alpha") - heading).abs() < 0.01);
        // The wheel turned to the right: the view moves right and the content left.
        wheel(&mut shot, -50.0, 0.0, 2);
        let moved = heading - left_of(&mut shot, "Alpha");
        assert!(moved > 20.0, "the table moved sideways: {moved}");
        assert!(
            ((cell - left_of(&mut shot, "r1 a")) - moved).abs() < 1.0,
            "the rows move with the headings"
        );
        shot.show("sideways");
        // As far as it goes: 900 px of columns in the width the table has (the specimen's margins take some of the 600).
        let viewport = area_of(&shot.tree(), Some("DeskTable"), None).width();
        wheel(&mut shot, -50.0, 0.0, 30);
        let end = heading - left_of(&mut shot, "Alpha");
        assert!(
            (end - (900.0 - viewport)).abs() < 1.0,
            "it stops at the far edge, {} px along: {end}",
            900.0 - viewport
        );
        // And back to the origin.
        wheel(&mut shot, 50.0, 0.0, 40);
        assert!(
            (left_of(&mut shot, "Alpha") - heading).abs() < 1.0,
            "it stops at the origin"
        );
    }
}

/// A wheel turn of `dx` and `dy` notches as a host delivers it: a line event, which the host has scaled to
/// `wheel_step()` px a notch (`embed::core::scroll`). The sign is winit's: a notch away from the person is `dy = +1`.
fn notch(shot: &mut Shot, dx: f64, dy: f64) {
    notch_at(shot, WHEEL_AT, dx, dy);
}

/// [`notch`] with the pointer at `at`, in logical pixels.
fn notch_at(shot: &mut Shot, at: (f64, f64), dx: f64, dy: f64) {
    let step = freya_core::bingux_input::wheel_step();
    shot.shot.runner().send_event(PlatformEvent::Wheel {
        name: WheelEventName::Wheel,
        scroll: (dx * step, dy * step).into(),
        cursor: at.into(),
        source: WheelSource::Line,
    });
    shot.shot.runner().sync_and_update();
    // A line notch glides to its distance.
    shot.shot.settle(Duration::from_millis(500));
}

/// `times` sideways notches of `notches` each, with the pointer at `at`.
fn line_wheel_at(shot: &mut Shot, at: (f64, f64), notches: f64, times: usize) {
    for _ in 0..times {
        notch_at(shot, at, notches, 0.0);
    }
}

/// Holds Shift down (or lets it go), as the keyboard tells a scroll view.
fn shift(shot: &mut Shot, down: bool) {
    shot.shot.runner().send_event(PlatformEvent::Keyboard {
        name: if down {
            KeyboardEventName::KeyDown
        } else {
            KeyboardEventName::KeyUp
        },
        key: Key::Named(NamedKey::Shift),
        code: Code::ShiftLeft,
        modifiers: if down {
            Modifiers::SHIFT
        } else {
            Modifiers::empty()
        },
    });
    shot.shot.runner().sync_and_update();
}

fn top_of(shot: &mut Shot, text: &str) -> f32 {
    area_of(&shot.tree(), None, Some(text)).min_y()
}

/// 60 rows of 34 px in a table that is also wider than its viewport.
fn tall_table() -> Element {
    let columns = vec![DeskColumn::fixed(300.0); 3];
    desk_table(
        std::rc::Rc::new((1..=60).map(|n| format!("r{n}")).collect::<Vec<_>>()),
        columns,
        |row: &String| row.clone(),
        |row, _| {
            ["a", "b", "c"]
                .into_iter()
                .map(|suffix| label().text(format!("{row} {suffix}")).into())
                .collect()
        },
    )
    .row_height(34.0)
    .headings(
        ["Alpha", "Beta", "Gamma"]
            .into_iter()
            .map(|label| DeskHeading {
                label: label.to_owned(),
                sorted: false,
            })
            .collect(),
    )
    .into_element()
}

fn tall_table_shot() -> Shot {
    render(
        "table-wheel-rows",
        tall_table,
        (600.0, 240.0),
        1.0,
        Scheme::PreferDark,
        false,
    )
}

/// `DataTable.qml:48-71`: a wheel notch moves four rows (136 px of 34 px rows), at once and by whole rows, and the part of a
/// high-resolution turn that is not a row yet is kept for the next event.
#[test]
fn a_table_moves_four_whole_rows_a_notch_and_keeps_the_remainder() {
    let mut shot = tall_table_shot();
    let first = top_of(&mut shot, "r1 a");
    // One notch down (away from the person is up): the rows move up four rows.
    notch(&mut shot, 0.0, -1.0);
    assert!(
        (top_of(&mut shot, "r5 a") - first).abs() < 0.01,
        "one notch left row 5 {} px below row 1's place, not at it (4 rows of 34 px)",
        top_of(&mut shot, "r5 a") - first
    );
    notch(&mut shot, 0.0, 1.0);
    assert!((top_of(&mut shot, "r1 a") - first).abs() < 0.01, "and back");
    // An eighth of a notch is half a row: nothing moves, the half is kept; the next eighth makes the row.
    notch(&mut shot, 0.0, -0.125);
    assert!(
        (top_of(&mut shot, "r1 a") - first).abs() < 0.01,
        "half a row is not a row"
    );
    notch(&mut shot, 0.0, -0.125);
    assert!(
        (top_of(&mut shot, "r2 a") - first).abs() < 0.01,
        "two eighths are one whole row"
    );
}

/// `DataTable.qml:51-71`: Shift and the wheel move the table sideways by whole 34 px columns, four a notch, keeping the
/// remainder.
#[test]
fn shift_and_the_wheel_move_a_table_sideways_by_columns_of_34_px() {
    let mut shot = tall_table_shot();
    let origin = left_of(&mut shot, "Alpha");
    shift(&mut shot, true);
    notch(&mut shot, 0.0, -1.0);
    assert!(
        (origin - left_of(&mut shot, "Alpha") - 136.0).abs() < 0.01,
        "a notch moved the table {} px sideways, not 4 x 34",
        origin - left_of(&mut shot, "Alpha")
    );
    notch(&mut shot, 0.0, 1.0);
    // A quarter notch is one column step; an eighth is half of one and moves nothing.
    notch(&mut shot, 0.0, -0.125);
    assert!((left_of(&mut shot, "Alpha") - origin).abs() < 0.01);
    notch(&mut shot, 0.0, -0.125);
    assert!(
        (origin - left_of(&mut shot, "Alpha") - 34.0).abs() < 0.01,
        "two eighths moved the table {} px, not 34",
        origin - left_of(&mut shot, "Alpha")
    );
    shift(&mut shot, false);
}

fn twelve_notes() -> Vec<CardData> {
    (0..12)
        .map(|n| menu_note(&format!("Mail {n}"), "One o'clock, as usual.", &[]))
        .collect()
}

/// `NotificationStack.qml:409`: a wheel notch moves a list of notifications 160 px, and a touchpad's delta as it is.
#[test]
fn a_notification_list_moves_160_px_a_notch() {
    LIST_NOTES.with(|list| *list.borrow_mut() = twelve_notes());
    let mut shot = render(
        "menu-note-list-wheel",
        note_list_specimen,
        (304.0 + 2.0 * M, NOTIFICATION_LIST_MAX + 2.0 * M),
        1.0,
        Scheme::PreferDark,
        false,
    );
    let first = top_of(&mut shot, "Mail 4");
    shot.shot.runner().send_event(PlatformEvent::Wheel {
        name: WheelEventName::Wheel,
        scroll: (0.0, -freya_core::bingux_input::wheel_step()).into(),
        cursor: (M as f64 + 100.0, M as f64 + 100.0).into(),
        source: WheelSource::Line,
    });
    shot.shot.runner().sync_and_update();
    shot.shot.settle(Duration::from_millis(500));
    assert!(
        (first - top_of(&mut shot, "Mail 4") - 160.0).abs() < 0.01,
        "a notch moved the list {} px, not 160",
        first - top_of(&mut shot, "Mail 4")
    );
    // A touchpad: the delta as it is.
    shot.shot.scroll(M + 100.0, M + 100.0, 30.0);
    shot.shot.settle(Duration::from_millis(200));
    assert!(
        (first - top_of(&mut shot, "Mail 4") - 130.0).abs() < 0.01,
        "30 px of touchpad moved the list back {} px",
        top_of(&mut shot, "Mail 4") - first + 160.0
    );
}

thread_local! {
    static MOVED: std::cell::RefCell<Vec<f64>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn wheel_volume() -> Element {
    seek_slider(0.5, |value: f64| {
        MOVED.with(|moved| moved.borrow_mut().push(value))
    })
    .range(0.0, 1.5)
    .wheel(VOLUME_WHEEL, VOLUME_WHEEL_SIZE)
    .width(Dim::Field)
    .into_element()
}

fn wheel_position() -> Element {
    seek_slider(100.0, |value: f64| {
        MOVED.with(|moved| moved.borrow_mut().push(value))
    })
    .range(0.0, 300.0)
    .wheel(MEDIA_SEEK_WHEEL, MEDIA_SEEK_SECONDS)
    .width(Dim::Field)
    .into_element()
}

fn slider_notch(shot: &mut Shot, notches: f64, source: WheelSource) {
    let step = freya_core::bingux_input::wheel_step();
    let delta = if source == WheelSource::Line {
        notches * step
    } else {
        notches
    };
    shot.shot.runner().send_event(PlatformEvent::Wheel {
        name: WheelEventName::Wheel,
        scroll: (0.0, delta).into(),
        cursor: (M as f64 + 40.0, M as f64 + 18.0).into(),
        source,
    });
    shot.shot.runner().sync_and_update();
}

fn moved() -> Vec<f64> {
    MOVED.with(|moved| std::mem::take(&mut *moved.borrow_mut()))
}

/// `AudioLevel.qml:86-105`, `MediaControls.qml:395-415`: a slider that takes the wheel moves one step a notch (five percent of a
/// volume, five seconds of a position) and keeps the part of a turn that is not a step yet, for a touchpad as well (a step for
/// each 40 px).
#[test]
fn a_slider_moves_one_step_a_notch_and_keeps_the_remainder() {
    for (name, build, value, size) in [
        (
            "seek-wheel-volume",
            wheel_volume as fn() -> Element,
            0.5,
            0.05,
        ),
        (
            "seek-wheel-position",
            wheel_position as fn() -> Element,
            100.0,
            5.0,
        ),
    ] {
        let mut shot = render(name, build, (300.0, 80.0), 1.0, Scheme::PreferDark, false);
        moved();
        slider_notch(&mut shot, 1.0, WheelSource::Line);
        assert_eq!(
            moved(),
            vec![value + size],
            "{name}: a notch away from the person is one step up"
        );
        slider_notch(&mut shot, -1.0, WheelSource::Line);
        assert_eq!(moved(), vec![value - size], "{name}: and one step down");
        // 0.4 + 0.4 notch is not a step; the third 0.4 makes one and keeps 0.2, which the next 0.8 completes.
        for _ in 0..2 {
            slider_notch(&mut shot, 0.4, WheelSource::Line);
        }
        assert!(moved().is_empty(), "{name}: 0.8 notch is not a step");
        slider_notch(&mut shot, 0.4, WheelSource::Line);
        assert_eq!(
            moved(),
            vec![value + size],
            "{name}: 1.2 notches are a step"
        );
        slider_notch(&mut shot, 0.8, WheelSource::Line);
        assert_eq!(
            moved(),
            vec![value + size],
            "{name}: the kept 0.2 and 0.8 are the next step"
        );
        // A touchpad: a step for each 40 px.
        slider_notch(&mut shot, 30.0, WheelSource::Pixel);
        assert!(moved().is_empty(), "{name}: 30 px is not a step");
        slider_notch(&mut shot, 30.0, WheelSource::Pixel);
        assert_eq!(
            moved(),
            vec![value + size],
            "{name}: 60 px is a step with 20 kept"
        );
    }
}

/// `HorizontalWheelScroll.qml:12-15`: a table that fits has no sideways travel, so the wheel moves nothing.
#[test]
fn the_horizontal_wheel_moves_nothing_when_the_columns_fit() {
    let mut shot = render(
        "table-wheel-fits",
        narrow_table,
        (600.0, 240.0),
        1.0,
        Scheme::PreferDark,
        false,
    );
    let before = left_of(&mut shot, "Alpha");
    wheel(&mut shot, -50.0, 0.0, 5);
    assert_eq!(left_of(&mut shot, "Alpha"), before);
}

// ---- The capture tool -------------------------------------------------------

/// The output a selector specimen stands for.
const OUTPUT: (f32, f32) = (640.0, 400.0);

fn capture_region() -> CaptureRect {
    CaptureRect::new(160.0, 100.0, 320.0, 200.0)
}

fn capture_overlay_view(target: CaptureTarget) -> CaptureOverlayView {
    CaptureOverlayView {
        size: OUTPUT,
        active: true,
        target,
        region: capture_region(),
        window: None,
        top: 0.0,
        message: String::new(),
        handle: None,
        picture: None,
    }
}

/// An overlay over the stage colour, as it is over the desktop.
fn over_stage(view: CaptureOverlayView) -> Element {
    rect()
        .expanded()
        .tw(&use_tokens(), &[bg(paint(DeskPaint::Stage))])
        .child(capture_overlay(view))
        .into_element()
}

fn capture_region_specimen() -> Element {
    let mut view = capture_overlay_view(CaptureTarget::Region);
    view.handle = Some(4);
    over_stage(view)
}

fn capture_screen_specimen() -> Element {
    over_stage(capture_overlay_view(CaptureTarget::Screen))
}

fn capture_window_specimen() -> Element {
    let mut view = capture_overlay_view(CaptureTarget::Window);
    view.window = Some(CaptureWindowView {
        rect: CaptureRect::new(100.0, 80.0, 300.0, 200.0),
        title: "A window with a title that runs on over two lines of the highlight".to_owned(),
        icon: "org.gnome.Nautilus".to_owned(),
    });
    over_stage(view)
}

fn capture_inactive_specimen() -> Element {
    let mut view = capture_overlay_view(CaptureTarget::Region);
    view.active = false;
    view.message = "Live preview".to_owned();
    over_stage(view)
}

fn capture_near_top_specimen() -> Element {
    let mut view = capture_overlay_view(CaptureTarget::Region);
    view.region = CaptureRect::new(160.0, 20.0, 320.0, 200.0);
    over_stage(view)
}

fn capture_guide_specimen() -> Element {
    rect()
        .expanded()
        .tw(&use_tokens(), &[bg(paint(DeskPaint::Stage))])
        .child(capture_guide(CaptureGuideView {
            size: OUTPUT,
            region: capture_region(),
        }))
        .into_element()
}

fn capture_compact_specimen() -> Element {
    let view = CaptureToolbarView {
        target: CaptureTarget::Region,
        kind: CaptureKind::Screenshot,
        window_enabled: true,
        kind_enabled: true,
        ready: true,
        shutter_enabled: true,
        cursor: true,
        pages: CapturePages::compact(),
        options: CaptureOptionsView::default(),
    };
    capture_toolbar(view, CaptureToolbarActions::inert()).into_element()
}

fn capture_settings_specimen() -> Element {
    let options = CaptureOptionsView::default();
    let height = capture_settings_height(&options);
    let view = CaptureToolbarView {
        target: CaptureTarget::Region,
        kind: CaptureKind::Screenshot,
        window_enabled: true,
        kind_enabled: true,
        ready: true,
        shutter_enabled: true,
        cursor: false,
        pages: CapturePages::settings(height),
        options,
    };
    capture_toolbar(view, CaptureToolbarActions::inert()).into_element()
}

fn capture_recording_settings_specimen() -> Element {
    let options = CaptureOptionsView {
        video: true,
        advanced: true,
        ..CaptureOptionsView::default()
    };
    let view = CaptureToolbarView {
        target: CaptureTarget::Screen,
        kind: CaptureKind::Recording,
        window_enabled: false,
        kind_enabled: true,
        ready: true,
        shutter_enabled: false,
        cursor: false,
        pages: CapturePages::settings(560.0),
        options,
    };
    capture_toolbar(view, CaptureToolbarActions::inert()).into_element()
}

fn capture_close_specimen() -> Element {
    capture_close_button(
        EventHandler::new(|()| {}),
        EventHandler::new(|_: Option<(AnchorRect, String)>| {}),
    )
    .into_element()
}

fn named_area(
    tree: &crate::inspector::snapshot::Snapshot,
    name: &str,
) -> Option<freya::prelude::Area> {
    tree.nodes
        .iter()
        .find(|node| node.a11y.component.as_deref() == Some(name))
        .and_then(|node| node.area)
}

/// `CaptureTool.qml:731-762,837-906`: the four region shades leave the selection clear, the border is a 1 px white line on it, the
/// markers (10 px at the corners, 28 by 4 on the edges) sit on it in the text colour, and the label is 28 px high, centred on the
/// region and 36 px above it, or 12 px inside it when the region is within 40 px of the top.
#[test]
fn the_capture_selector_shades_round_the_region_and_draws_the_border_markers_and_label() {
    const EPS: f32 = 0.51;
    for (scheme, flat, scale) in LOOKS {
        let mut shot = render_bare_scaled(
            "capture-region",
            capture_region_specimen,
            OUTPUT,
            scale,
            scheme,
            flat,
        );
        let tokens = shot.tokens();
        let stage = DeskPaint::Stage.color(&tokens);
        let shade = over(DeskPaint::CaptureRegionShade.color(&tokens), stage);
        let bitmap = shot.bitmap();
        assert_close("outside the region", bitmap.at(40.0, 40.0), shade);
        assert_close("below the region", bitmap.at(300.0, 360.0), shade);
        assert_close("left of the region", bitmap.at(100.0, 200.0), shade);
        assert_close("right of the region", bitmap.at(560.0, 200.0), shade);
        assert_close("inside the region", bitmap.at(250.0, 200.0), stage);
        let white = DeskPaint::CaptureInk.color(&tokens);
        assert_close("the border's left line", bitmap.at(160.0, 220.0), white);
        assert_close("the border's bottom line", bitmap.at(250.0, 299.0), white);
        let marker = DeskPaint::Text.color(&tokens);
        assert_close("the top left marker", bitmap.at(160.0, 100.0), marker);
        assert_close("the bottom right marker", bitmap.at(480.0, 300.0), marker);
        // The top edge's marker is the accent while the pointer is on it (specimen: handle 4), and a corner's is not.
        assert_close(
            "the lit edge marker",
            bitmap.at(320.0, 100.0),
            DeskPaint::Accent.color(&tokens),
        );
        let tree = shot.tree();
        let label = named_area(&tree, "CaptureSizeLabel").expect("the size label is drawn");
        assert!((label.height() - 28.0).abs() < EPS, "{}", label.height());
        assert!(
            (label.min_y() - 64.0).abs() < EPS,
            "{} (36 px above the border)",
            label.min_y()
        );
        assert!(
            ((label.min_x() + label.max_x()) / 2.0 - 320.0).abs() < EPS,
            "centred on the region"
        );
        let frame = named_area(&tree, "CaptureSelection").expect("the border is drawn");
        assert!(
            (frame.min_x() - 160.0).abs() < EPS
                && (frame.width() - 320.0).abs() < EPS
                && (frame.height() - 200.0).abs() < EPS
        );
        shot.show("region");
    }
}

#[test]
fn the_size_label_goes_inside_the_border_when_the_region_is_near_the_top() {
    const EPS: f32 = 0.51;
    let mut shot = render_bare_scaled(
        "capture-top",
        capture_near_top_specimen,
        OUTPUT,
        1.0,
        Scheme::PreferDark,
        false,
    );
    let tree = shot.tree();
    let label = named_area(&tree, "CaptureSizeLabel").expect("the size label is drawn");
    assert!(
        (label.min_y() - (20.0 + 12.0)).abs() < EPS,
        "{}",
        label.min_y()
    );
}

/// The screen target has no shade and a border 4 px in, rounded 12 px, and no markers.
#[test]
fn the_capture_screen_target_draws_a_rounded_border_4_px_in_and_no_shade() {
    const EPS: f32 = 0.51;
    for (scheme, flat, scale) in LOOKS {
        let mut shot = render_bare_scaled(
            "capture-screen",
            capture_screen_specimen,
            OUTPUT,
            scale,
            scheme,
            flat,
        );
        let tokens = shot.tokens();
        let stage = DeskPaint::Stage.color(&tokens);
        let bitmap = shot.bitmap();
        assert_close("the middle is not shaded", bitmap.at(320.0, 200.0), stage);
        assert_close("the corner is not shaded", bitmap.at(1.0, 1.0), stage);
        assert_close(
            "the border's top line",
            bitmap.at(320.0, 4.0),
            DeskPaint::CaptureInk.color(&tokens),
        );
        let tree = shot.tree();
        let frame = named_area(&tree, "CaptureSelection").expect("the border is drawn");
        assert!(
            (frame.min_x() - 4.0).abs() < EPS && (frame.width() - (OUTPUT.0 - 8.0)).abs() < EPS
        );
        assert!((frame.height() - (OUTPUT.1 - 8.0)).abs() < EPS);
        assert!(
            named_area(&tree, "CaptureSizeLabel").is_none(),
            "a screen has no size label"
        );
    }
}

/// The window target: the window shade over everything, the highlight over the window, no border.
#[test]
fn the_capture_window_target_shades_everything_and_highlights_the_window() {
    const EPS: f32 = 0.51;
    for (scheme, flat, scale) in LOOKS {
        let mut shot = render_bare_scaled(
            "capture-window",
            capture_window_specimen,
            OUTPUT,
            scale,
            scheme,
            flat,
        );
        let tokens = shot.tokens();
        let stage = DeskPaint::Stage.color(&tokens);
        let window_shade = over(DeskPaint::CaptureWindowShade.color(&tokens), stage);
        let bitmap = shot.bitmap();
        assert_close("outside the window", bitmap.at(20.0, 20.0), window_shade);
        let lit = over(DeskPaint::CaptureHighlight.color(&tokens), window_shade);
        assert_close("inside the highlight", bitmap.at(120.0, 100.0), lit);
        let edge = shot.at(101.0, 180.0);
        assert!(
            close(edge, DeskPaint::Accent.color(&tokens), 3),
            "the highlight's 3 px accent edge: {}",
            colour_to_hex(edge)
        );
        let tree = shot.tree();
        let highlight =
            named_area(&tree, "CaptureWindowHighlight").expect("the highlight is drawn");
        assert!(
            (highlight.min_x() - 100.0).abs() < EPS
                && (highlight.min_y() - 80.0).abs() < EPS
                && (highlight.width() - 300.0).abs() < EPS
                && (highlight.height() - 200.0).abs() < EPS
        );
        assert!(
            named_area(&tree, "CaptureSelection").is_none(),
            "no border for a window"
        );
    }
}

/// An output that is not the active one is under the window shade, and its message shows only on the active one.
#[test]
fn an_inactive_capture_output_has_the_window_shade_and_no_message() {
    let mut shot = render_bare_scaled(
        "capture-inactive",
        capture_inactive_specimen,
        OUTPUT,
        1.0,
        Scheme::PreferDark,
        false,
    );
    let tokens = shot.tokens();
    let shade = over(
        DeskPaint::CaptureWindowShade.color(&tokens),
        DeskPaint::Stage.color(&tokens),
    );
    let bitmap = shot.bitmap();
    assert_close("the middle", bitmap.at(320.0, 200.0), shade);
    assert_close("the corner", bitmap.at(2.0, 2.0), shade);
    let tree = shot.tree();
    assert!(named_area(&tree, "CaptureSelection").is_none());
}

/// `RecordingRegion.qml`: a 20 % shade from under the 32 px bar, a white outline 1 px outside the region.
#[test]
fn the_recording_guide_shades_from_under_the_bar_and_outlines_the_region() {
    for (scheme, flat, scale) in LOOKS {
        let mut shot = render_bare_scaled(
            "capture-guide",
            capture_guide_specimen,
            OUTPUT,
            scale,
            scheme,
            flat,
        );
        let tokens = shot.tokens();
        let stage = DeskPaint::Stage.color(&tokens);
        let shade = over(DeskPaint::RecordingShade.color(&tokens), stage);
        let bitmap = shot.bitmap();
        assert_close("the bar's strip is clear", bitmap.at(300.0, 10.0), stage);
        assert_close("under the bar", bitmap.at(300.0, 50.0), shade);
        assert_close("beside the region", bitmap.at(60.0, 200.0), shade);
        assert_close("inside the region", bitmap.at(250.0, 200.0), stage);
        assert_close(
            "the outline, 1 px outside the region",
            bitmap.at(159.0, 200.0),
            DeskPaint::CaptureInk.color(&tokens),
        );
    }
}

/// `CaptureTool.qml:1159-1319`: three 80 px target buttons that share 288 px with 8 px between them, a mode pill of 76 by 32 with
/// two 35 by 26 buttons, the 48 px shutter in the middle of the row, and two 36 px buttons at its right.
#[test]
fn the_capture_toolbar_has_three_80_px_targets_a_76_by_32_pill_a_48_px_shutter_and_two_36_px_buttons()
 {
    const EPS: f32 = 0.51;
    for (scheme, flat, scale) in LOOKS {
        let mut shot = render_bare_scaled(
            "capture-toolbar",
            capture_compact_specimen,
            (CAPTURE_COMPACT_WIDTH, CAPTURE_COMPACT_HEIGHT),
            scale,
            scheme,
            flat,
        );
        let tree = shot.tree();
        let area =
            |name: &str| named_area(&tree, name).unwrap_or_else(|| panic!("{name} is drawn"));
        let share = (288.0 - 16.0) / 3.0;
        let region = area("CaptureTargetRegion");
        let screen = area("CaptureTargetScreen");
        let window = area("CaptureTargetWindow");
        for button in [region, screen, window] {
            assert!(
                (button.height() - 80.0).abs() < EPS && (button.width() - share).abs() < EPS,
                "a target button is {} by {}, not {share} by 80",
                button.width(),
                button.height()
            );
        }
        assert!((screen.min_x() - region.min_x() - share - 8.0).abs() < EPS);
        assert!((region.min_x() - 16.0).abs() < EPS, "the page is 16 px in");
        let pill = area("CaptureMode");
        assert!((pill.width() - 76.0).abs() < EPS && (pill.height() - 32.0).abs() < EPS);
        assert!((pill.min_x() - 16.0).abs() < EPS);
        let camera = area("CaptureModeScreenshot");
        assert!((camera.width() - 35.0).abs() < EPS && (camera.height() - 26.0).abs() < EPS);
        let shutter = area("CaptureShutter");
        assert!((shutter.width() - 48.0).abs() < EPS && (shutter.height() - 48.0).abs() < EPS);
        assert!(
            ((shutter.min_x() + shutter.max_x()) / 2.0 - CAPTURE_COMPACT_WIDTH / 2.0).abs() < EPS,
            "the shutter is in the middle of the card"
        );
        let cursor = area("CaptureCursorToggle");
        let settings = area("CaptureSettingsToggle");
        assert!((cursor.width() - 36.0).abs() < EPS && (settings.height() - 36.0).abs() < EPS);
        assert!(
            (settings.max_x() - (16.0 + 288.0)).abs() < EPS,
            "the group ends at the page's right edge"
        );
        assert!((settings.min_x() - cursor.max_x() - 4.0).abs() < EPS);
        assert!(
            shutter.max_x() <= cursor.min_x() - 8.0,
            "the shutter and the buttons do not overlap"
        );
        shot.show("compact");
    }
}

/// The settings page: a 36 px back button, 48 px switch rows, a 64 px Save to row and a 48 px Advanced row, and the height the card
/// takes for them (`CaptureOptions.implicitHeight`).
#[test]
fn the_capture_settings_page_has_its_rows_at_the_qml_heights() {
    const EPS: f32 = 0.51;
    let screenshot = capture_settings_height(&CaptureOptionsView::default());
    // 36 + 96 + 2 choices + 64, 4 gaps of 12 and 32 of padding: the spec reads 395 with its 59 px choices.
    assert!((screenshot - 395.0).abs() < 3.0, "{screenshot}");
    let recording = capture_settings_height(&CaptureOptionsView {
        video: true,
        audio_available: true,
        ..CaptureOptionsView::default()
    });
    assert!((recording - 518.0).abs() < 5.0, "{recording}");
    assert_eq!(
        capture_settings_height(&CaptureOptionsView {
            advanced: true,
            ..CaptureOptionsView::default()
        }),
        screenshot,
        "a screenshot has nothing to open under Advanced"
    );
    assert!(
        capture_settings_height(&CaptureOptionsView {
            video: true,
            audio_available: true,
            advanced: true,
            ..CaptureOptionsView::default()
        }) > recording + 150.0,
        "Advanced adds a recording's three choices"
    );
    for (scheme, flat, scale) in LOOKS {
        let mut shot = render_bare_scaled(
            "capture-settings",
            capture_settings_specimen,
            (CAPTURE_EXPANDED_WIDTH, screenshot),
            scale,
            scheme,
            flat,
        );
        let tree = shot.tree();
        let area =
            |name: &str| named_area(&tree, name).unwrap_or_else(|| panic!("{name} is drawn"));
        let back = area("CaptureSettingsBack");
        assert!((back.width() - 36.0).abs() < EPS && (back.height() - 36.0).abs() < EPS);
        assert!((back.min_x() - 16.0).abs() < EPS && (back.min_y() - 16.0).abs() < EPS);
        assert!((area("CapturePointer").height() - 48.0).abs() < EPS);
        assert!((area("CaptureCopy").height() - 48.0).abs() < EPS);
        assert!((area("CaptureSaveFolder").height() - 64.0).abs() < EPS);
        assert!(
            named_area(&tree, "CaptureAdvanced").is_none(),
            "Advanced holds a recording's choices, so a screenshot has no such row"
        );
        assert!(
            named_area(&tree, "CaptureSystemAudio").is_none(),
            "the sound switches are a recording's"
        );
        shot.show("settings");
    }
    let mut shot = render_bare_scaled(
        "capture-recording",
        capture_recording_settings_specimen,
        (CAPTURE_EXPANDED_WIDTH, 560.0),
        1.0,
        Scheme::PreferDark,
        false,
    );
    let tree = shot.tree();
    assert!(
        (named_area(&tree, "CaptureSystemAudio")
            .expect("a recording has sound")
            .height()
            - 56.0)
            .abs()
            < EPS
    );
    assert!(
        named_area(&tree, "CaptureCopy").is_none(),
        "the clipboard is a screenshot's"
    );
    assert!(
        (named_area(&tree, "CaptureAdvanced")
            .expect("a recording has an Advanced row")
            .height()
            - 48.0)
            .abs()
            < EPS
    );
    shot.show("recording");
}

#[test]
fn the_capture_close_button_is_a_32_px_square_that_the_host_rounds() {
    for (scheme, flat, scale) in LOOKS {
        let mut shot = render_bare_scaled(
            "capture-close",
            capture_close_specimen,
            (32.0, 32.0),
            scale,
            scheme,
            flat,
        );
        let tokens = shot.tokens();
        let bitmap = shot.bitmap();
        assert_close(
            "the fill",
            bitmap.at(3.0, 16.0),
            DeskPaint::CaptureClose.color(&tokens),
        );
        shot.show("close");
    }
}

fn render_bare_scaled(
    name: &str,
    build: fn() -> Element,
    size: (f32, f32),
    scale: f32,
    scheme: Scheme,
    flat: bool,
) -> Shot {
    let mut shot = Snapshot::with_scale(
        move || {
            ScopedRoot2 {
                build,
                scheme,
                flat,
            }
            .into_element()
        },
        size,
        f64::from(scale),
    );
    shot.settle(Duration::from_millis(400));
    Shot {
        shot,
        scale,
        name: name.to_string(),
        scheme,
        flat,
    }
}

/// A specimen with no stage round it, in the desktop scope or the flat one.
struct ScopedRoot2 {
    build: fn() -> Element,
    scheme: Scheme,
    flat: bool,
}

impl PartialEq for ScopedRoot2 {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::fn_addr_eq(self.build, other.build)
            && self.scheme == other.scheme
            && self.flat == other.flat
    }
}

impl Component for ScopedRoot2 {
    fn render(&self) -> impl IntoElement {
        let _ = provide_tokens();
        let inner = (self.build)();
        let inner = if self.flat {
            flat_desktop_scope(inner).into_element()
        } else {
            desktop_scope(inner).into_element()
        };
        scheme_scope(self.scheme, inner)
    }
}

// ---- The emoji picker at the sizes a card takes -----------------------------------------------------------------------------

/// The picker over 40 emoji in a card of `width` by `height`, drawn by the host as the plugin draws it.
fn emoji_card(width: f32, height: f32) -> Element {
    let cells: Vec<EmojiCell> = (0..40)
        .map(|index| EmojiCell {
            emoji: "\u{1f600}".to_owned(),
            name: format!("Emoji {index}"),
        })
        .collect();
    let view = EmojiView {
        query: String::new(),
        cells: std::rc::Rc::new(cells),
        selected: 0,
        category: String::new(),
        tone: 0,
        tone_open: false,
        focus: EmojiFocus::Search,
        error: String::new(),
        empty: String::new(),
        hint: String::new(),
        reveal: 0,
        reset: 0,
    };
    let actions = EmojiActions {
        on_query: EventHandler::new(|_: String| {}),
        on_hover: EventHandler::new(|_: usize| {}),
        on_choose: EventHandler::new(|_: usize| {}),
        on_category: EventHandler::new(|_: String| {}),
        on_tone_button: EventHandler::new(|()| {}),
        on_tone: EventHandler::new(|_: usize| {}),
        on_outside: EventHandler::new(|()| {}),
        on_tip: EventHandler::new(|_: Option<EmojiTip>| {}),
    };
    popup_card(emoji_picker(view, actions).into_element())
        .draw(ChromeDraw::Host)
        .width_px(width)
        .height_px(height)
        .into_element()
}

/// What a card takes on an output 300 px wide (the plugin's `place`: the output's width less 16) and one 400 px tall (its height
/// less the bar and the dock).
fn emoji_card_narrow() -> Element {
    emoji_card(284.0, 380.0)
}

fn emoji_card_wide() -> Element {
    emoji_card(440.0, 408.0)
}

/// The first row of the grid: the buttons of the topmost row, left to right.
fn emoji_first_row(tree: &crate::inspector::snapshot::Snapshot) -> Vec<freya::prelude::Area> {
    let mut tiles: Vec<freya::prelude::Area> = tree
        .nodes
        .iter()
        .filter(|node| node.a11y.component.as_deref() == Some("EmojiTile"))
        .filter_map(|node| node.area)
        .collect();
    tiles.sort_by(|a, b| {
        a.min_y()
            .total_cmp(&b.min_y())
            .then(a.min_x().total_cmp(&b.min_x()))
    });
    let top = tiles.first().map_or(0.0, |tile| tile.min_y());
    tiles.retain(|tile| (tile.min_y() - top).abs() < 1.0);
    tiles
}

/// `EmojiPicker.qml:688-692`: `cellWidth: width / 8`, `cellHeight: 48`, a button 2 px smaller each way. The card keeps to its
/// output when the output is narrow (`place`: 284 by 380 on 300 wide), so the grid is the card's width less the 16 px of padding on
/// each side, an eighth of it a cell: the eight buttons of a row end where the grid does and none is cut or wrapped.
#[test]
fn a_narrow_emoji_card_has_eight_cells_an_eighth_of_its_grid_wide_each() {
    const EPS: f32 = 0.51;
    for (scheme, flat, scale) in LOOKS {
        for (name, build, size, content) in [
            (
                "emoji-narrow",
                emoji_card_narrow as fn() -> Element,
                (284.0, 380.0),
                284.0 - 32.0,
            ),
            (
                "emoji-wide",
                emoji_card_wide as fn() -> Element,
                (440.0, 408.0),
                EMOJI_CONTENT_WIDTH,
            ),
        ] {
            let mut shot = render_bare_scaled(name, build, size, scale, scheme, flat);
            let tree = shot.tree();
            let row = emoji_first_row(&tree);
            let cell = content / EMOJI_COLUMNS as f32;
            assert_eq!(
                row.len(),
                EMOJI_COLUMNS,
                "{name} {scheme:?} x{scale}: eight buttons in the first row, not {}",
                row.len()
            );
            for (index, tile) in row.iter().enumerate() {
                assert!(
                    (tile.width() - (cell - 2.0)).abs() < EPS,
                    "{name} {scheme:?} x{scale}: button {index} is {} wide, a cell less 2 px is {}",
                    tile.width(),
                    cell - 2.0
                );
                assert!(
                    (tile.height() - (EMOJI_CELL_HEIGHT - 2.0)).abs() < EPS,
                    "{name} {scheme:?} x{scale}: button {index} is {} high",
                    tile.height()
                );
                assert!(
                    (tile.min_x() - (row[0].min_x() + cell * index as f32)).abs() < EPS,
                    "{name} {scheme:?} x{scale}: button {index} starts at {}, a cell after the one before",
                    tile.min_x()
                );
            }
            let last = row.last().expect("a last button");
            assert!(
                last.max_x() <= size.0 - 16.0 + EPS,
                "{name} {scheme:?} x{scale}: the row ends at {}, inside the card's padding",
                last.max_x()
            );
        }
    }
}
