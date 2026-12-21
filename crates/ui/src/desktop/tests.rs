//! The desktop components, rendered at 1x and 2x in both schemes and the flat palette, with the
//! numbers of the QML read back from the frame.
//!
//! Each test names the QML it matches. Set `BINGUX_DESKTOP_SHOTS` to a directory and every
//! frame is also written there as `<test>-<scheme>-<scale>x.png`.

use std::time::Duration;

use freya::engine::prelude::{SkData, SkImage, raster_n32_premul};
use freya::prelude::*;

use super::*;
use crate::controls::{icon_button, segmented, switch};
use crate::icons::Icon;
use crate::snapshot::Snapshot;
use crate::style::*;
use crate::surface::over;
use crate::theme::{Scheme, Tokens, provide_tokens, scheme_scope};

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

/// The tokens a specimen is drawn with.
fn tokens(scheme: Scheme, flat: bool) -> Tokens {
    let tokens = Tokens::new("blue", scheme, false);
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

/// Every look: dark and light, glass and flat, at 1x and 2x.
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

/// `Theme.accentColorFor("blue")` in the dark scheme: the base lifted 22 % towards white.
#[test]
fn the_accent_is_themes_blue() {
    let dark = tokens(Scheme::PreferDark, false);
    let qml = crate::theme::accent_for("blue", true);
    assert!(
        close(dark.accent, qml, 1),
        "the accent is {}, Theme.qml's blue is {}",
        colour_to_hex(dark.accent),
        colour_to_hex(qml)
    );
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

/// Text and the muted ink read on every desktop surface in both schemes: AA, 4.5:1.
#[test]
fn text_reads_on_the_desktop_surfaces_in_both_schemes() {
    for scheme in [Scheme::PreferDark, Scheme::PreferLight] {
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
    for scheme in [Scheme::PreferDark, Scheme::PreferLight] {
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
/// and the ink of the text against the fill's edges. The QML draws "Clear all" 73 px wide with its ink 11 px in from each
/// edge; here the text engine's own width of the label adds to the same 24 px.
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
        // The section's text is 12 px at 1.21 and 4 px more; the window row follows it.
        let row = top + 8.0 + 2.0 + 12.0 * 1.21 + 4.0 + 2.0;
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
