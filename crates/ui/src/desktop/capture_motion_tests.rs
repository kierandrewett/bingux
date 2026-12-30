//! The capture toolbar's settings page, frame by frame: a headless window steps the animation clock 16 ms at a time, and the tests
//! read the turn the Advanced row's chevron is drawn with in each frame.
//!
//! In the QML the chevron of a navigation row turns over `Theme.motion` (120 ms) along out cubic when the row's state changes
//! (`ControlRow.qml:186-191`, used by `CaptureOptionRow` for Advanced). The test flips Advanced with a key and holds each frame's
//! turn to the curve.

use std::time::Duration;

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

/// How far the Advanced row's chevron is turned in the frame just drawn, in degrees: the rotation of the element in the row's right
/// end that carries one. The glyph itself is a few pixels across, too few to read an angle from its ink.
fn turn(shot: &mut Snapshot, area: Area) -> f32 {
    shot.runner()
        .find(|node, element| {
            let at = node.layout().visible_area();
            let in_the_right_end = at.min_x() >= area.max_x() - 34.0
                && at.max_x() <= area.max_x()
                && at.min_y() >= area.min_y()
                && at.max_y() <= area.max_y();
            let rotation = element.effect()?.rotation?;
            in_the_right_end.then_some(rotation)
        })
        .expect("the Advanced row's chevron is drawn turned")
}

fn out_cubic(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0) - 1.0;
    t * t * t + 1.0
}

/// `frames` frames after a flip: how far round the chevron has turned in each, in degrees.
fn turns(shot: &mut Snapshot, area: Area, frames: usize) -> Vec<f32> {
    (0..frames)
        .map(|_| {
            frame(shot);
            turn(shot, area)
        })
        .collect()
}

#[test]
fn the_advanced_chevron_turns_a_quarter_over_120_ms_along_out_cubic_and_back() {
    let mut shot = shot(Scene { start_open: false });
    let area = row(&mut shot);
    assert!(
        turn(&mut shot, area).abs() < 0.5,
        "Advanced shut: a chevron that does not turn"
    );
    shot.key(Key::Character("x".into()));
    let opening = turns(&mut shot, area, 12);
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
    let closing = turns(&mut shot, area, 12);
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
    let open = turn(&mut shot, area);
    frame(&mut shot);
    let after = turn(&mut shot, area);
    assert!(
        (open - 90.0).abs() < 0.5 && (after - open).abs() < 0.5,
        "a chevron that mounts open is a quarter turned and does not turn: {open} then {after}"
    );
}
