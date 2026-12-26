//! A header bar in an embed root, as the compositor's titlebar plugin mounts it for a window it frames: the same `Screen`,
//! `HeaderBar` and `WindowControls` an application uses for a title-only window, told by its host whether the window is the active
//! one and whether it is maximised, asking its host for what a click on it means. The tests hold what a host reads and what a
//! person sees:
//!
//! * the title and the window buttons dim while the window is not active, in both schemes at 1x and 2x, and nothing else does;
//! * the maximise button shows Restore while the host says the window is maximised;
//! * the slim bar is the title bar token tall (32 px, 44 px at compact density) and a full header bar is still 48 px, and the content
//!   starts under the hairline, so a host that frames a window reads the room the bar takes from the layout;
//! * a press away from the controls asks for a move, two close together ask for the double-click action, the middle and secondary
//!   buttons ask for theirs, and a press on a button asks for nothing else.

use std::time::{Duration, Instant};

use super::{HeaderBar, Screen, WindowControls};
use crate::component::ComponentName;
use crate::embed::{
    Appearance, EmbedRoot, PointerButton, Rect, Scheme, TitlebarClick, WindowRequest,
};
use freya::prelude::*;

use crate::style::*;

const WIDTH: f32 = 420.0;
const HEIGHT: f32 = 160.0;
const FRAME: Duration = Duration::from_millis(16);

fn appearance(scheme: Scheme) -> Appearance {
    Appearance {
        scheme,
        reduced_motion: true,
        ..Appearance::default()
    }
}

/// The root a host mounts for a framed window: what an application's title-only window is.
fn bar_root(scheme: Scheme, scale: f64) -> EmbedRoot {
    let mut root = EmbedRoot::new(
        || {
            Screen::new(
                HeaderBar::new("Terminal")
                    .slim(true)
                    .trailing(WindowControls),
            )
            .content(rect().component("Body"))
            .into_element()
        },
        (WIDTH, HEIGHT),
        scale,
        appearance(scheme),
    );
    root.set_waker(|| {});
    root
}

/// How long a root shows nothing before it is at rest: an icon is rasterised on a worker and lands some milliseconds after the
/// frame that asked for it, with empty frames between, so three quiet frames in a row are not rest.
const QUIET: Duration = Duration::from_millis(250);

/// Ticks and draws until the root has shown nothing for [`QUIET`].
fn settle(root: &mut EmbedRoot, pixels: &mut Vec<u8>) {
    pixels.resize(root.pixel_buffer_len(), 0);
    let mut quiet_since: Option<Instant> = None;
    for _ in 0..400 {
        root.tick(Instant::now());
        if root.render(pixels).is_empty() {
            if quiet_since.get_or_insert_with(Instant::now).elapsed() >= QUIET {
                return;
            }
        } else {
            quiet_since = None;
        }
        std::thread::sleep(FRAME);
    }
}

fn shown(root: &mut EmbedRoot) -> Vec<u8> {
    // A root that has nothing new to draw leaves the buffer alone: ask for the whole picture each time.
    root.invalidate();
    let mut pixels = Vec::new();
    settle(root, &mut pixels);
    pixels
}

/// The pixels of `area` (logical pixels) as `[r, g, b, a]` rows.
fn crop(root: &EmbedRoot, pixels: &[u8], area: Rect) -> Vec<[u8; 4]> {
    let scale = root.scale() as f32;
    let (width, _) = root.pixel_size();
    let (left, top) = ((area.x * scale) as usize, (area.y * scale) as usize);
    let (right, bottom) = (
        ((area.x + area.width) * scale) as usize,
        ((area.y + area.height) * scale) as usize,
    );
    let mut out = Vec::new();
    for row in top..bottom {
        for column in left..right {
            let at = (row * width as usize + column) * 4;
            out.push([pixels[at], pixels[at + 1], pixels[at + 2], pixels[at + 3]]);
        }
    }
    out
}

/// How far, in total over the area, the pixels are from `fill`: how much ink there is against the bar's own tone.
fn contrast(pixels: &[[u8; 4]], fill: [u8; 4]) -> u64 {
    pixels
        .iter()
        .map(|pixel| {
            pixel
                .iter()
                .zip(fill)
                .map(|(a, b)| u64::from(a.abs_diff(b)))
                .sum::<u64>()
        })
        .sum()
}

fn bar_area(root: &EmbedRoot) -> Rect {
    root.components("HeaderBar")[0].rect
}

fn title_area(root: &EmbedRoot) -> Rect {
    // Where a centred title of this length sits.
    let bar = bar_area(root);
    Rect {
        x: bar.width / 2.0 - 60.0,
        y: bar.y,
        width: 120.0,
        height: bar.height,
    }
}

fn buttons_area(root: &EmbedRoot) -> Rect {
    let controls = root.components("WindowControls")[0].rect;
    Rect {
        x: controls.x,
        y: controls.y,
        width: controls.width,
        height: controls.height,
    }
}

const SCHEMES: [Scheme; 2] = [Scheme::PreferDark, Scheme::PreferLight];

#[test]
fn a_window_that_is_not_active_dims_its_title_and_its_buttons_and_nothing_else() {
    for scheme in SCHEMES {
        for scale in [1.0, 2.0] {
            let mut root = bar_root(scheme, scale);
            let lit = shown(&mut root);
            let (title, buttons) = (title_area(&root), buttons_area(&root));
            let fill = crop(
                &root,
                &lit,
                Rect {
                    x: 2.0,
                    y: 2.0,
                    width: 2.0,
                    height: 2.0,
                },
            )[0];
            root.set_window_active(false);
            let dim = shown(&mut root);
            let case = format!("{scheme:?} at {scale}x");
            assert!(
                contrast(&crop(&root, &dim, title), fill)
                    < contrast(&crop(&root, &lit, title), fill),
                "{case}: the title is closer to the bar's tone without the keyboard"
            );
            assert!(
                contrast(&crop(&root, &dim, buttons), fill)
                    < contrast(&crop(&root, &lit, buttons), fill),
                "{case}: the glyphs are closer to the bar's tone without the keyboard"
            );
            let bar = bar_area(&root);
            let nothing_else = Rect {
                x: 0.0,
                y: bar.height,
                width: WIDTH,
                height: HEIGHT - bar.height,
            };
            assert_eq!(
                crop(&root, &dim, nothing_else),
                crop(&root, &lit, nothing_else),
                "{case}: the content under the bar does not change"
            );
            assert_eq!(
                crop(
                    &root,
                    &dim,
                    Rect {
                        x: 0.0,
                        y: 0.0,
                        width: 40.0,
                        height: bar.height
                    }
                ),
                crop(
                    &root,
                    &lit,
                    Rect {
                        x: 0.0,
                        y: 0.0,
                        width: 40.0,
                        height: bar.height
                    }
                ),
                "{case}: the fill does not change"
            );
            root.set_window_active(true);
            assert_eq!(
                shown(&mut root),
                lit,
                "{case}: an active window is drawn as it was"
            );
        }
    }
}

#[test]
fn a_root_starts_active_and_not_maximised_and_the_host_can_say_otherwise() {
    let mut root = bar_root(Scheme::PreferDark, 1.0);
    shown(&mut root);
    let labels = |root: &EmbedRoot| -> Vec<String> {
        root.components("WindowControl")
            .into_iter()
            .map(|control| control.label)
            .collect()
    };
    assert_eq!(
        labels(&root),
        vec![
            crate::tr!("ui-window-minimise"),
            crate::tr!("ui-window-maximise"),
            crate::tr!("ui-window-close-button")
        ]
    );
    let restored = shown(&mut root);
    root.set_maximized(true);
    let maximised = shown(&mut root);
    assert_eq!(labels(&root)[1], crate::tr!("ui-window-restore"));
    let controls = root.components("WindowControl");
    let (minimise, maximise, close) = (controls[0].rect, controls[1].rect, controls[2].rect);
    assert_eq!(
        crop(&root, &restored, minimise),
        crop(&root, &maximised, minimise),
        "the minimise button is the same"
    );
    assert_ne!(
        crop(&root, &restored, maximise),
        crop(&root, &maximised, maximise),
        "the maximise button shows its restore glyph"
    );
    assert_eq!(
        crop(&root, &restored, close),
        crop(&root, &maximised, close),
        "the close button is the same"
    );
    root.set_maximized(false);
    assert_eq!(shown(&mut root), restored);
}

#[test]
fn the_slim_bar_is_the_title_bar_token_tall_in_both_schemes_and_the_content_starts_under_its_hairline()
 {
    for scheme in SCHEMES {
        for scale in [1.0, 2.0] {
            let mut root = bar_root(scheme, scale);
            shown(&mut root);
            let bar = bar_area(&root);
            let case = format!("{scheme:?} at {scale}x");
            assert_eq!(
                bar.height,
                Dim::TitleBar.px_in(SizeClass::Regular),
                "{case}: the slim bar is the token tall"
            );
            assert_eq!(
                bar.height, 32.0,
                "{case}: 32 logical pixels at regular density"
            );
            assert_eq!(bar.width, WIDTH);
            let body = root.components("Body")[0].rect;
            assert_eq!(
                body.y,
                Dim::TitleBar.px_in(SizeClass::Regular) + Dim::Hairline.px_in(SizeClass::Regular),
                "{case}: the screen's hairline lies between the bar and the content"
            );
            let controls = root.components("WindowControl");
            for control in &controls {
                assert_eq!(
                    (control.rect.width, control.rect.height),
                    (
                        Dim::WindowControl.px_in(SizeClass::Regular),
                        Dim::WindowControl.px_in(SizeClass::Regular)
                    )
                );
                assert_eq!(
                    control.rect.y,
                    (Dim::TitleBar.px_in(SizeClass::Regular)
                        - Dim::WindowControl.px_in(SizeClass::Regular))
                        / 2.0,
                    "{case}: each button is centred on the bar, 4 px above and below"
                );
            }
        }
    }
}

#[test]
fn a_header_bar_that_is_not_slim_is_still_the_header_token_tall() {
    for scheme in SCHEMES {
        let mut root = EmbedRoot::new(
            || {
                Screen::new(HeaderBar::new("Terminal").trailing(WindowControls))
                    .content(rect().component("Body"))
                    .into_element()
            },
            (WIDTH, HEIGHT),
            1.0,
            appearance(scheme),
        );
        root.set_waker(|| {});
        shown(&mut root);
        assert_eq!(
            bar_area(&root).height,
            Dim::Header.px_in(SizeClass::Regular)
        );
        assert_eq!(bar_area(&root).height, 48.0);
    }
}

fn press(root: &mut EmbedRoot, x: f32, y: f32, button: PointerButton) -> Vec<WindowRequest> {
    root.pointer_move(x, y);
    root.tick(Instant::now());
    root.pointer_down(x, y, button);
    root.pointer_up(x, y, button);
    root.tick(Instant::now());
    root.take_requests()
}

#[test]
fn a_press_on_the_bar_asks_for_a_move_two_close_together_for_the_double_click_and_the_other_buttons_for_theirs()
 {
    let mut root = bar_root(Scheme::PreferDark, 1.0);
    shown(&mut root);
    // The double-click window is measured on the test clock, from here: two presses a few milliseconds apart on a loaded
    // machine are not a slow double click, and the time between the pairs is a move of the clock and not a sleep.
    let _clock = crate::clock::install();
    let (x, y) = (90.0, bar_area(&root).height / 2.0);
    assert_eq!(
        press(&mut root, x, y, PointerButton::Left),
        vec![WindowRequest::DragMove],
        "a press away from the controls asks to move the window"
    );
    assert_eq!(
        press(&mut root, x + 1.0, y, PointerButton::Left),
        vec![WindowRequest::Titlebar {
            click: TitlebarClick::Double,
            at: (x + 1.0, y)
        }],
        "a second press close by and soon after is the double click, and asks for no move"
    );
    assert_eq!(
        press(&mut root, x, y, PointerButton::Left),
        vec![WindowRequest::DragMove],
        "both presses were spent: a third is the first of a new pair"
    );
    crate::clock::advance(crate::shell::TITLEBAR_DOUBLE_CLICK + FRAME);
    assert_eq!(
        press(&mut root, x, y, PointerButton::Left),
        vec![WindowRequest::DragMove],
        "a press after the double-click time is a new one"
    );
    assert_eq!(
        press(&mut root, x + 80.0, y, PointerButton::Left),
        vec![WindowRequest::DragMove],
        "a press far from the last is not its double"
    );
    assert_eq!(
        press(&mut root, x, y, PointerButton::Middle),
        vec![WindowRequest::Titlebar {
            click: TitlebarClick::Middle,
            at: (x, y)
        }]
    );
    assert_eq!(
        press(&mut root, x, y, PointerButton::Right),
        vec![WindowRequest::Titlebar {
            click: TitlebarClick::Right,
            at: (x, y)
        }]
    );
}

#[test]
fn a_press_on_a_window_button_acts_on_release_and_asks_for_no_move() {
    let mut root = bar_root(Scheme::PreferDark, 1.0);
    shown(&mut root);
    let controls = root.components("WindowControl");
    let centre = |at: usize| {
        let rect = controls[at].rect;
        (rect.x + rect.width / 2.0, rect.y + rect.height / 2.0)
    };
    let (x, y) = centre(0);
    assert_eq!(
        press(&mut root, x, y, PointerButton::Left),
        vec![WindowRequest::Minimize]
    );
    let (x, y) = centre(1);
    assert_eq!(
        press(&mut root, x, y, PointerButton::Left),
        vec![WindowRequest::ToggleMaximize]
    );
    let (x, y) = centre(2);
    assert_eq!(
        press(&mut root, x, y, PointerButton::Left),
        vec![WindowRequest::Close]
    );
    assert_eq!(
        press(&mut root, x, y, PointerButton::Middle),
        Vec::<WindowRequest>::new(),
        "a middle click on a button is the button's, not the bar's"
    );
}

#[derive(PartialEq, Clone)]
struct Specimen;

impl Component for Specimen {
    fn render(&self) -> impl IntoElement {
        use_provide_context(|| super::InactiveWindow);
        Screen::new(
            HeaderBar::new("Terminal")
                .slim(true)
                .trailing(WindowControls),
        )
        .content(rect().component("Body"))
    }
}

#[test]
fn a_picture_of_an_inactive_window_draws_what_a_window_without_the_keyboard_draws() {
    for scheme in SCHEMES {
        let mut real = bar_root(scheme, 1.0);
        real.set_window_active(false);
        let dim = shown(&mut real);
        let mut picture = EmbedRoot::new(
            || Specimen.into_element(),
            (WIDTH, HEIGHT),
            1.0,
            appearance(scheme),
        );
        picture.set_waker(|| {});
        assert_eq!(shown(&mut picture), dim, "{scheme:?}");
    }
}
