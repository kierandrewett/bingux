//! The capture toolbar's settings page, frame by frame: a headless window steps the animation clock 16 ms at a time, and the tests
//! read the pixels of the Advanced row's chevron.
//!
//! In the QML the chevron of a navigation row turns over `Theme.motion` (120 ms) along out cubic when the row's state changes
//! (`ControlRow.qml:186-191`, used by `CaptureOptionRow` for Advanced). The test flips Advanced with a key and holds each frame's
//! turn to the curve.

use std::time::Duration;

use freya::engine::prelude::{SkData, SkImage, raster_n32_premul};
use freya::prelude::*;
use torin::prelude::Area;

use super::*;
use crate::snapshot::Snapshot;
use crate::theme::{Scheme, provide_tokens, scheme_scope};

/// The wall time of a frame, longer than the clock's 34 ms tick cap.
const STEP: Duration = Duration::from_millis(40);
/// The clock's speed that makes a capped 34 ms tick 16.5 ms, cut to 16: every frame moves every animation by exactly 16 ms.
const SPEED: f32 = 0.4853;
/// The card the page is on: a recording's settings page with Advanced shut leaves room for the rows Advanced opens.
const SIZE: (f32, f32) = (CAPTURE_EXPANDED_WIDTH, 720.0);
/// The motion of the chevron, in milliseconds (`Theme.motion`).
const TURN_MS: f32 = 120.0;

#[derive(Clone, PartialEq)]
struct Scene {
    start_open: bool,
}

impl Component for Scene {
    fn render(&self) -> impl IntoElement {
        let _ = provide_tokens();
        let start = self.start_open;
        let mut open = use_state(move || start);
        let options = CaptureOptionsView {
            video: true,
            advanced: open(),
            ..CaptureOptionsView::default()
        };
        let view = CaptureToolbarView {
            target: CaptureTarget::Region,
            kind: CaptureKind::Recording,
            window_enabled: true,
            kind_enabled: true,
            ready: true,
            shutter_enabled: true,
            cursor: false,
            pages: CapturePages::settings(SIZE.1),
            options,
        };
        let page = rect()
            .on_global_key_down(move |event: Event<KeyboardEventData>| {
                if event.key == Key::Character("x".into()) {
                    let next = !*open.peek();
                    open.set(next);
                }
            })
            .child(capture_toolbar(view, CaptureToolbarActions::inert()));
        scheme_scope(Scheme::PreferDark, desktop_scope(page).into_element())
    }
}

fn shot(scene: Scene) -> Snapshot {
    let mut shot = Snapshot::new(move || scene.clone().into(), SIZE);
    shot.settle(Duration::from_millis(300));
    shot.runner().animation_clock().set_speed(SPEED);
    shot
}

/// One frame: the same 16 ms of animation every time.
fn frame(shot: &mut Snapshot) {
    shot.runner().poll_n(STEP, 1);
}

/// Where the Advanced row is.
fn row(shot: &mut Snapshot) -> Area {
    let tree = crate::inspector::snapshot::Snapshot::capture_headless(shot.runner(), 1.0);
    tree.nodes
        .iter()
        .find(|node| node.a11y.component.as_deref() == Some("CaptureAdvanced"))
        .and_then(|node| node.area)
        .expect("the Advanced row is drawn")
}

/// Which way the chevron points: the vector from the weight of the pixels of the row's right end that are brighter than its fill to
/// the weight of the part of that ink farthest from it (the arms' ends). It turns with the chevron about whatever point the chevron
/// is placed on, so where the glyph sits in the row does not matter, only that it has a pointing end.
fn ink(shot: &mut Snapshot, area: Area) -> (f32, f32) {
    let png = shot.runner().render();
    let image = SkImage::from_encoded(SkData::new_copy(&png)).expect("the frame decodes");
    let mut surface =
        raster_n32_premul((image.width(), image.height())).expect("a surface to read from");
    surface.canvas().draw_image(&image, (0, 0), None);
    let info = surface.canvas().image_info();
    let row_bytes = info.min_row_bytes();
    let mut bytes = vec![0u8; info.compute_byte_size(row_bytes)];
    assert!(
        surface
            .canvas()
            .read_pixels(&info, &mut bytes, row_bytes, (0, 0))
    );
    let (left, right) = (area.max_x() - 34.0, area.max_x() - 6.0);
    let (top, bottom) = (area.min_y(), area.max_y());
    let luma = |x: usize, y: usize| {
        let at = y * row_bytes + x * 4;
        (u32::from(bytes[at + 2]) + u32::from(bytes[at + 1]) + u32::from(bytes[at])) as f32 / 3.0
    };
    let base = luma(left as usize, top as usize + 2);
    let mut ink = Vec::new();
    let (mut weight, mut sum_x, mut sum_y, mut strongest) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
    for y in top as usize..bottom as usize {
        for x in left as usize..right as usize {
            let amount = (luma(x, y) - base).max(0.0);
            weight += amount;
            sum_x += amount * x as f32;
            sum_y += amount * y as f32;
            strongest = strongest.max(amount);
            ink.push((x as f32, y as f32, amount));
        }
    }
    assert!(weight > 0.0, "the chevron is drawn");
    let (middle_x, middle_y) = (sum_x / weight, sum_y / weight);
    // The ink that counts is what is at least a quarter as bright as the brightest pixel; its far part is what lies at least 0.7 of the
    // farthest distance from the middle.
    let counted = ink
        .iter()
        .filter(|(_, _, amount)| *amount >= strongest / 4.0);
    let reach = counted
        .clone()
        .map(|(x, y, _)| (x - middle_x).hypot(y - middle_y))
        .fold(0.0f32, f32::max);
    let (mut far, mut far_x, mut far_y) = (0.0f32, 0.0f32, 0.0f32);
    for (x, y, amount) in counted {
        if (x - middle_x).hypot(y - middle_y) >= 0.7 * reach {
            far += amount;
            far_x += amount * x;
            far_y += amount * y;
        }
    }
    assert!(far > 0.0, "the chevron has ends");
    (far_x / far - middle_x, far_y / far - middle_y)
}

/// The angle of the chevron's ink from the angle it has shut, in degrees.
fn turned(of: (f32, f32), shut: (f32, f32)) -> f32 {
    let angle = |(x, y): (f32, f32)| y.atan2(x).to_degrees();
    let mut turn = angle(of) - angle(shut);
    while turn < -180.0 {
        turn += 360.0;
    }
    while turn > 180.0 {
        turn -= 360.0;
    }
    turn
}

fn out_cubic(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0) - 1.0;
    t * t * t + 1.0
}

/// `frames` frames after a flip: how far round the chevron has turned in each, in degrees.
fn turns(shot: &mut Snapshot, area: Area, shut: (f32, f32), frames: usize) -> Vec<f32> {
    (0..frames)
        .map(|_| {
            frame(shot);
            turned(ink(shot, area), shut)
        })
        .collect()
}

#[test]
fn the_advanced_chevron_turns_a_quarter_over_120_ms_along_out_cubic_and_back() {
    let mut shot = shot(Scene { start_open: false });
    let area = row(&mut shot);
    let shut = ink(&mut shot, area);
    shot.key(Key::Character("x".into()));
    let opening = turns(&mut shot, area, shut, 12);
    let open = *opening.last().expect("frames");
    assert!(
        (open.abs() - 90.0).abs() < 8.0,
        "Advanced open turns the chevron a quarter: {opening:?}"
    );
    let sign = open.signum();
    for (index, degrees) in opening.iter().enumerate() {
        // The first frame after the flip starts the motion: frame `n` is `n` steps of 16 ms in.
        let at = (index as f32 * 16.0).min(TURN_MS);
        let want = 90.0 * out_cubic(at / TURN_MS);
        let lag = 90.0 * out_cubic(((index as f32 - 1.0).max(0.0) * 16.0).min(TURN_MS) / TURN_MS);
        let got = degrees * sign;
        assert!(
            got >= lag.min(want) - 12.0 && got <= want.max(lag) + 12.0,
            "frame {index}: {got:.1} degrees, the curve has {lag:.1} to {want:.1}: {opening:?}"
        );
    }
    let part_way = opening
        .iter()
        .filter(|degrees| (10.0..80.0).contains(&(degrees.abs())))
        .count();
    assert!(
        part_way >= 2,
        "the chevron is seen part of the way, not turned at once: {opening:?}"
    );

    shot.key(Key::Character("x".into()));
    let closing = turns(&mut shot, area, shut, 12);
    assert!(
        closing.last().expect("frames").abs() < 8.0,
        "shut again, it points as it did: {closing:?}"
    );
    assert!(
        closing
            .iter()
            .any(|degrees| (10.0..80.0).contains(&degrees.abs())),
        "and turns back over frames: {closing:?}"
    );
}

#[test]
fn a_page_that_opens_with_advanced_open_has_the_chevron_turned_already() {
    let mut shot = shot(Scene { start_open: true });
    let area = row(&mut shot);
    let open = ink(&mut shot, area);
    frame(&mut shot);
    let after = ink(&mut shot, area);
    assert!(
        turned(after, open).abs() < 2.0,
        "a chevron that mounts open does not turn: {open:?} then {after:?}"
    );
}
