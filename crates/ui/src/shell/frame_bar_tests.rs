//! The frame bar is the titlebar of a bingux-ui window for a window the compositor frames: the same height, title type, glyphs,
//! spacing, hover and pressed layers, in both colour schemes at 1x and 2x. These tests hold it to a real window's header (a
//! [`Screen`] over a [`HeaderBar`] with [`WindowControls`]), pixel by pixel, so the two cannot drift: what a header bar changes,
//! the frame bar must follow or these fail.
//!
//! Set `BINGUX_FRAME_SHOTS` to a directory and each frame is also written there as `<test>-<case>.png`.

use std::time::Duration;

use freya::engine::prelude::{SkData, SkImage, raster_n32_premul};
use freya::prelude::*;

use super::frame_bar::{FrameBar, FrameButton, FrameButtonState, FrameMetrics, FramePart};
use super::{HeaderBar, Screen, WindowControls};
use crate::snapshot::Snapshot;
use crate::style::*;
use crate::surface::use_tokens;
use crate::theme::{Scheme, provide_tokens, scheme_scope};
use crate::window::WindowHost;

const SCHEMES: [Scheme; 2] = [Scheme::PreferDark, Scheme::PreferLight];
const SCALES: [f64; 2] = [1.0, 2.0];
/// A bar's width: wide enough for a title and the buttons, and wide enough that a window is a desktop one and not a phone (a
/// narrower one is drawn at the compact density, whose header is 56 px).
const WIDTH: f32 = crate::theme::NARROW_BELOW + 40.0;

#[derive(Clone, PartialEq)]
enum Subject {
    /// A window's own header, in a screen: the bar and the hairline under it.
    Header(String),
    Frame(FrameBar),
}

#[derive(PartialEq)]
struct Root {
    scheme: Scheme,
    subject: Subject,
}

impl Component for Root {
    fn render(&self) -> impl IntoElement {
        let _ = provide_tokens();
        let inner: Element = match &self.subject {
            Subject::Header(title) => WindowHost::new(
                Screen::new(HeaderBar::new(title.clone()).trailing(WindowControls))
                    .content(rect().expanded()),
            )
            .into_element(),
            Subject::Frame(bar) => rect().expanded().child(bar.clone()).into_element(),
        };
        scheme_scope(self.scheme, inner)
    }
}

/// A decoded frame: premultiplied bytes of the device pixels, rows packed.
struct Frame {
    bytes: Vec<u8>,
    width: usize,
    height: usize,
}

fn shoot(scheme: Scheme, scale: f64, subject: Subject) -> (Snapshot, Frame) {
    let mut shot = Snapshot::with_scale(
        move || {
            Root {
                scheme,
                subject: subject.clone(),
            }
            .into_element()
        },
        (WIDTH, 120.0),
        scale,
    );
    shot.settle(Duration::from_millis(400));
    let frame = frame(&mut shot);
    (shot, frame)
}

fn frame(shot: &mut Snapshot) -> Frame {
    let png = shot.runner().render();
    let image = SkImage::from_encoded(SkData::new_copy(&png)).expect("the frame decodes");
    let mut surface =
        raster_n32_premul((image.width(), image.height())).expect("a surface to read from");
    surface.canvas().draw_image(&image, (0, 0), None);
    let info = surface.canvas().image_info();
    let row = info.min_row_bytes();
    let mut bytes = vec![0u8; info.compute_byte_size(row)];
    assert!(surface.canvas().read_pixels(&info, &mut bytes, row, (0, 0)));
    assert_eq!(row, image.width() as usize * 4, "rows are packed");
    Frame {
        bytes,
        width: image.width() as usize,
        height: image.height() as usize,
    }
}

/// How the same area of two frames differs: the largest channel difference, and how many pixels differ by more than `over`.
struct Diff {
    max: u8,
    over: usize,
    pixels: usize,
}

/// Compares the logical rectangle `(x, y, width, height)` of two frames drawn at `scale`.
fn compare(
    a: &Frame,
    b: &Frame,
    scale: f64,
    (x, y, width, height): (f32, f32, f32, f32),
    over: u8,
) -> Diff {
    let px = |value: f32| (f64::from(value) * scale).round() as usize;
    let (left, top) = (px(x), px(y));
    let (right, bottom) = (
        (px(x + width)).min(a.width).min(b.width),
        (px(y + height)).min(a.height).min(b.height),
    );
    let mut diff = Diff {
        max: 0,
        over: 0,
        pixels: 0,
    };
    for row in top..bottom {
        for column in left..right {
            let at = (row * a.width + column) * 4;
            let at_b = (row * b.width + column) * 4;
            let worst = (0..4)
                .map(|channel| a.bytes[at + channel].abs_diff(b.bytes[at_b + channel]))
                .max()
                .unwrap_or(0);
            diff.max = diff.max.max(worst);
            diff.over += usize::from(worst > over);
            diff.pixels += 1;
        }
    }
    diff
}

fn show(name: &str, shot: &mut Snapshot) {
    if let Ok(dir) = std::env::var("BINGUX_FRAME_SHOTS") {
        shot.save(format!("{dir}/{name}.png"));
    }
}

fn case(scheme: Scheme, scale: f64) -> String {
    format!(
        "{}-{scale}x",
        if scheme.is_dark() { "dark" } else { "light" }
    )
}

#[test]
fn the_bar_is_the_headers_48_px_and_the_hairline_under_it() {
    let metrics = FrameMetrics::desktop();
    assert_eq!(metrics.bar, 48.0);
    assert_eq!(metrics.hairline, 1.0);
    assert_eq!(
        metrics.height(),
        49.0,
        "the window's content starts under the bar and its hairline"
    );
    assert_eq!(metrics.button, 24.0, "the circles are the header's 24 px");
    assert_eq!(metrics.target, 32.0, "a hand presses 32 px, as on a header");
    assert_eq!(metrics.cluster(), 80.0, "three circles and two 4 px gaps");
}

#[test]
fn the_buttons_sit_on_the_right_inset_and_the_title_is_centred_between_them() {
    let metrics = FrameMetrics::desktop();
    let layout = metrics.layout(400.0, 60.0);
    // The close circle ends 8 px from the edge, as on every header: its 32 px target reaches 2 px past that.
    let close = layout.buttons[2];
    assert_eq!(
        close.0 + (metrics.target + metrics.button) / 2.0,
        400.0 - 8.0
    );
    assert_eq!(
        layout.buttons[0].1, 8.0,
        "the 32 px targets are centred in the 48 px bar"
    );
    assert_eq!(
        layout.buttons[1].0 - layout.buttons[0].0,
        28.0,
        "the circles are 4 px apart"
    );
    let (x, width) = layout.title.expect("a title");
    assert_eq!(width, 60.0);
    assert_eq!(
        x + width / 2.0,
        200.0,
        "a title that fits is centred on the bar, not on the room left of the buttons"
    );
    assert_eq!(layout.height, 49.0);
}

#[test]
fn a_title_too_long_to_centre_starts_after_the_leading_edge_and_stops_at_the_buttons() {
    let metrics = FrameMetrics::desktop();
    let layout = metrics.layout(400.0, 380.0);
    let (x, width) = layout.title.expect("a title");
    assert!(
        x >= 24.0 - 0.5,
        "it starts 24 px in, clear of the edge: {x}"
    );
    assert!(
        x + width <= 400.0 - metrics.pad - metrics.cluster() - metrics.gap - metrics.pad + 0.5,
        "it stops before the buttons: {x} + {width}"
    );
    assert_eq!(
        metrics.layout(400.0, 0.0).title,
        None,
        "an empty title has no box"
    );
    assert_eq!(
        metrics.layout(60.0, 300.0).title,
        None,
        "a bar with no room shows no title"
    );
}

#[test]
fn the_frame_bar_is_a_windows_header_in_both_schemes_at_1x_and_2x() {
    let metrics = FrameMetrics::desktop();
    let height = metrics.height();
    // A title that fits, a short one and one that does not fit the room between the buttons.
    for title in [
        "Terminal",
        "N",
        "A title that is far too long to fit between the three window buttons of this bar",
    ] {
        for scheme in SCHEMES {
            for scale in SCALES {
                let (mut header, expected) =
                    shoot(scheme, scale, Subject::Header(title.to_owned()));
                let (mut frame_bar, got) =
                    shoot(scheme, scale, Subject::Frame(FrameBar::new(title, WIDTH)));
                let what = format!("{title:?}, {}", case(scheme, scale));
                show(&format!("header-{}", case(scheme, scale)), &mut header);
                show(&format!("frame-{}", case(scheme, scale)), &mut frame_bar);
                // The fill, the hairline and the buttons agree to the pixel; the title can differ in its anti-aliasing where a
                // header lays it out at a fraction of a pixel.
                let rest = compare(&got, &expected, scale, (0.0, 0.0, WIDTH, height), 2);
                let title_box = metrics
                    .layout(WIDTH, metrics.title_width(title))
                    .title
                    .map_or(0.0, |(_, width)| width);
                let allowed = (title_box * metrics.bar) as usize * (scale * scale) as usize / 3;
                assert!(
                    rest.over <= allowed,
                    "{what}: {} of {} pixels differ, the title may account for {allowed} (largest difference {})",
                    rest.over,
                    rest.pixels,
                    rest.max
                );
                let fill = compare(&got, &expected, scale, (0.0, 0.0, 90.0, height), 0);
                assert_eq!(
                    fill.over, 0,
                    "{what}: the bar's start, with no title, is the header's to the pixel (largest difference {})",
                    fill.max
                );
                let buttons = compare(
                    &got,
                    &expected,
                    scale,
                    (WIDTH - 100.0, 0.0, 100.0, height),
                    0,
                );
                assert_eq!(
                    buttons.over, 0,
                    "{what}: the buttons and the hairline are the header's to the pixel (largest difference {})",
                    buttons.max
                );
            }
        }
    }
}

#[test]
fn a_hovered_or_pressed_button_is_the_headers_in_both_schemes_at_1x_and_2x() {
    let metrics = FrameMetrics::desktop();
    let layout = metrics.layout(WIDTH, 0.0);
    for scheme in SCHEMES {
        for scale in SCALES {
            for (at, button) in FrameButton::ALL.into_iter().enumerate() {
                let (x, y) = layout.buttons[at];
                let centre = (x + metrics.target / 2.0, y + metrics.target / 2.0);
                for pressed in [false, true] {
                    let (mut header, _) =
                        shoot(scheme, scale, Subject::Header("Terminal".to_owned()));
                    let pointer = (centre.0 * scale as f32, centre.1 * scale as f32);
                    header.hover(pointer.0, pointer.1);
                    header.settle(Duration::from_millis(200));
                    if pressed {
                        header.press(pointer);
                        header.settle(Duration::from_millis(200));
                    }
                    let expected = frame(&mut header);
                    show(
                        &format!(
                            "header-{button:?}-{}-{}",
                            if pressed { "pressed" } else { "hover" },
                            case(scheme, scale)
                        ),
                        &mut header,
                    );
                    let bar = FrameBar::new("Terminal", WIDTH);
                    let bar = if pressed {
                        bar.pressed(Some(button))
                    } else {
                        bar.hovered(Some(button))
                    };
                    let (mut drawn, got) = shoot(scheme, scale, Subject::Frame(bar));
                    let what = format!(
                        "{button:?} {}, {}",
                        if pressed { "pressed" } else { "hovered" },
                        case(scheme, scale)
                    );
                    show(
                        &format!(
                            "button-{button:?}-{}-{}",
                            if pressed { "pressed" } else { "hover" },
                            case(scheme, scale)
                        ),
                        &mut drawn,
                    );
                    let area = (x, y, metrics.target, metrics.target);
                    let diff = compare(&got, &expected, scale, area, 2);
                    assert_eq!(
                        diff.over, 0,
                        "{what}: the button is the header's to within 2 levels (largest difference {})",
                        diff.max
                    );
                    let rest = compare(
                        &got,
                        &frame_of(scheme, scale),
                        scale,
                        (0.0, 0.0, 90.0, metrics.height()),
                        0,
                    );
                    assert_eq!(rest.over, 0, "{what}: nothing else on the bar changes");
                }
            }
        }
    }
}

/// The resting frame bar with no title, for what must not change under a hovered button.
fn frame_of(scheme: Scheme, scale: f64) -> Frame {
    shoot(
        scheme,
        scale,
        Subject::Frame(FrameBar::new("Terminal", WIDTH)),
    )
    .1
}

#[test]
fn a_window_that_is_not_active_mutes_its_title_and_its_glyphs() {
    let metrics = FrameMetrics::desktop();
    for scheme in SCHEMES {
        let (_, active) = shoot(
            scheme,
            1.0,
            Subject::Frame(FrameBar::new("Terminal", WIDTH)),
        );
        let (mut dim, inactive) = shoot(
            scheme,
            1.0,
            Subject::Frame(FrameBar::new("Terminal", WIDTH).active(false)),
        );
        show(&format!("inactive-{}", case(scheme, 1.0)), &mut dim);
        let fill = compare(
            &active,
            &inactive,
            1.0,
            (0.0, 0.0, 90.0, metrics.height()),
            0,
        );
        assert_eq!(
            fill.over, 0,
            "the fill does not change: it is the chrome tone either way"
        );
        let title = metrics
            .layout(WIDTH, metrics.title_width("Terminal"))
            .title
            .expect("a title");
        let title_area = (title.0, 0.0, title.1, metrics.bar);
        assert!(
            compare(&active, &inactive, 1.0, title_area, 8).over > 20,
            "the title is drawn in another ink"
        );
        let buttons = (WIDTH - 100.0, 0.0, 100.0, metrics.bar);
        assert!(
            compare(&active, &inactive, 1.0, buttons, 8).over > 20,
            "the glyphs are drawn in another ink"
        );
    }
}

#[test]
fn the_maximise_button_of_a_maximised_window_is_the_restore_button() {
    let metrics = FrameMetrics::desktop();
    let layout = metrics.layout(WIDTH, 0.0);
    let area = (
        layout.buttons[1].0,
        layout.buttons[1].1,
        metrics.target,
        metrics.target,
    );
    for scheme in SCHEMES {
        let (_, plain) = shoot(
            scheme,
            1.0,
            Subject::Frame(FrameBar::new("Terminal", WIDTH)),
        );
        let (mut restored, maximised) = shoot(
            scheme,
            1.0,
            Subject::Frame(FrameBar::new("Terminal", WIDTH).maximised(true)),
        );
        show(&format!("restore-{}", case(scheme, 1.0)), &mut restored);
        assert!(
            compare(&plain, &maximised, 1.0, area, 8).over > 10,
            "the glyph is another one"
        );
        let others = [layout.buttons[0], layout.buttons[2]];
        for (x, y) in others {
            assert_eq!(
                compare(
                    &plain,
                    &maximised,
                    1.0,
                    (x, y, metrics.target, metrics.target),
                    0
                )
                .over,
                0,
                "the other buttons stay"
            );
        }
        assert_eq!(
            FrameButton::Maximise.icon_name(true),
            "window-restore-symbolic"
        );
        assert_eq!(
            FrameButton::Maximise.icon_name(false),
            "window-maximize-symbolic"
        );
        assert_eq!(
            FrameButton::Minimise.icon_name(false),
            "window-minimize-symbolic"
        );
        assert_eq!(FrameButton::Close.icon_name(false), "window-close-symbolic");
    }
}

#[test]
fn a_part_drawn_alone_is_what_the_whole_bar_shows_where_it_goes() {
    // A host draws each part into a picture of its own and puts the pictures where the layout says; the whole bar in one tree is
    // those parts at the same places, so a part's own picture is the bar's pixels over its box.
    let metrics = FrameMetrics::desktop();
    let layout = metrics.layout(WIDTH, 0.0);
    let (x, y) = layout.buttons[2];
    for scheme in SCHEMES {
        for scale in SCALES {
            let part = FramePart::Button {
                button: FrameButton::Close,
                maximised: false,
                active: true,
                state: FrameButtonState::Hovered,
            };
            let side = metrics.target;
            // The part sits in the corner of a window as wide as the bar's: a window narrower than a desktop one is drawn at the compact
            // density, and the part must be drawn at the regular density the plugin's picture has.
            let mut alone = Snapshot::with_scale(
                move || {
                    Root2 {
                        scheme,
                        part: part.clone(),
                    }
                    .into_element()
                },
                (WIDTH, 120.0),
                scale,
            );
            alone.settle(Duration::from_millis(400));
            let part_frame = frame(&mut alone);
            let (_, whole) = shoot(
                scheme,
                scale,
                Subject::Frame(FrameBar::new("", WIDTH).hovered(Some(FrameButton::Close))),
            );
            let at = |value: f32| (f64::from(value) * scale).round() as usize;
            show(&format!("part-alone-{}", case(scheme, scale)), &mut alone);
            // The largest difference, and where it is: the row and column of the part, the channel, and the two values.
            let mut worst = (0u8, 0usize, 0usize, 0usize, 0u8, 0u8);
            let mut over = 0usize;
            let edge = at(side);
            for row in 0..edge {
                for column in 0..edge {
                    let alone_at = (row * part_frame.width + column) * 4;
                    let whole_at = ((at(y) + row) * whole.width + at(x) + column) * 4;
                    let behind = &whole.bytes[whole_at..whole_at + 4];
                    for channel in 0..4 {
                        let (a, b) = (part_frame.bytes[alone_at + channel], behind[channel]);
                        over += usize::from(a.abs_diff(b) > 2);
                        if a.abs_diff(b) > worst.0 {
                            worst = (a.abs_diff(b), row, column, channel, a, b);
                        }
                    }
                }
            }
            // The circle's edge is anti-aliased in the same place and still differs by a few levels on a pixel or two, from where the
            // renderer starts a path's coverage; nothing but those edge pixels may differ.
            assert!(
                worst.0 <= 8 && over <= 12,
                "{}: the close button alone is the bar's pixels where it is opaque (largest difference {} at row {}, column {}, channel {}: {} alone, {} in the bar; {over} channels differ by more than 2)",
                case(scheme, scale),
                worst.0,
                worst.1,
                worst.2,
                worst.3,
                worst.4,
                worst.5
            );
        }
    }
}

#[derive(PartialEq)]
struct Root2 {
    scheme: Scheme,
    part: FramePart,
}

impl Component for Root2 {
    fn render(&self) -> impl IntoElement {
        let _ = provide_tokens();
        scheme_scope(self.scheme, OnChrome(self.part.clone()))
    }
}

/// A part on the chrome tone, as it lies on the bar.
#[derive(PartialEq)]
struct OnChrome(FramePart);

impl Component for OnChrome {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        rect().expanded().tw(&tokens, &[bg(Paint::Sidebar)]).child(
            rect()
                .width(Size::px(FrameMetrics::desktop().target))
                .height(Size::px(FrameMetrics::desktop().target))
                .child(self.0.element()),
        )
    }
}
