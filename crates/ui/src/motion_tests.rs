//! Reveal, frame by frame: the height of a revealed block through an open, a
//! close and a close that is turned around half way. Each test drives the
//! headless app on the animation clock's manual time, one frame of motion at a
//! time, and reads where the box below the reveal sits. The machine's load
//! decides nothing: a frame is as long as the test says.

use std::time::Duration;

use freya::prelude::*;

use super::*;
use crate::snapshot::Snapshot;
use crate::theme::provide_tokens;

/// A frame at 60 Hz.
const FRAME: Duration = Duration::from_micros(16_667);
const SIZE: (f32, f32) = (400.0, 500.0);
/// The header that toggles the reveal.
const HEADER: f32 = 40.0;
/// The revealed content.
const BODY: f32 = 120.0;
/// The marker box below the reveal, whose top edge tracks the reveal's height.
const MARKER: f32 = 24.0;

#[derive(PartialEq, Clone, Copy)]
struct Scene {
    start_open: bool,
}

impl Component for Scene {
    fn render(&self) -> impl IntoElement {
        let tokens = provide_tokens();
        let start = self.start_open;
        let mut open = use_state(move || start);
        rect()
            .expanded()
            .tw(&tokens, &[flex_col()])
            .child(
                rect()
                    .width(Size::fill())
                    .height(Size::px(HEADER))
                    .on_press(move |_| open.set(!open())),
            )
            .child(reveal(
                open(),
                rect()
                    .width(Size::fill())
                    .height(Size::px(BODY))
                    .tw(&tokens, &[bg(Paint::Danger)]),
            ))
            .child(
                rect()
                    .width(Size::fill())
                    .height(Size::px(MARKER))
                    .tw(&tokens, &[bg(Paint::Accent)]),
            )
    }
}

fn shot(start_open: bool) -> Snapshot {
    let mut shot = Snapshot::new(move || Scene { start_open }.into(), SIZE);
    shot.settle(Duration::from_millis(100));
    shot.use_manual_time();
    shot
}

/// The top edge of the marker box now.
fn marker_top(shot: &mut Snapshot) -> f32 {
    shot.runner()
        .find_many(|node, _| {
            let area = node.layout().area;
            ((area.height() - MARKER).abs() < 0.01 && area.width() > 100.0).then(|| area.min_y())
        })
        .first()
        .copied()
        .expect("the marker box")
}

fn click_header(shot: &mut Snapshot) {
    shot.click(50.0, HEADER / 2.0);
}

/// One frame that took `by` on the manual clock. Returns the marker's top edge.
fn frame(shot: &mut Snapshot, by: Duration) -> f32 {
    shot.frame(by);
    marker_top(shot)
}

/// The marker's top edge after each of `frames` frames of 60 Hz motion.
fn run(shot: &mut Snapshot, frames: usize) -> Vec<f32> {
    (0..frames).map(|_| frame(shot, FRAME)).collect()
}

#[test]
fn a_reveal_that_mounts_closed_or_open_does_not_animate() {
    let mut closed = shot(false);
    assert_eq!(marker_top(&mut closed), HEADER);
    let mut open = shot(true);
    assert_eq!(marker_top(&mut open), HEADER + BODY);
}

#[test]
fn opening_grows_the_height_smoothly_to_the_content() {
    let mut shot = shot(false);
    click_header(&mut shot);
    let tops = run(&mut shot, 14);
    assert!(
        tops.windows(2).all(|pair| pair[1] >= pair[0]),
        "never shrinks: {tops:?}"
    );
    assert!(
        tops.iter()
            .any(|top| *top > HEADER + 1.0 && *top < HEADER + BODY - 1.0)
    );
    assert_eq!(*tops.last().unwrap(), HEADER + BODY);
    // No frame jumps by more than a third of the content: the edge moves
    // continuously.
    assert!(
        tops.windows(2).all(|pair| pair[1] - pair[0] < BODY / 3.0),
        "no jump: {tops:?}"
    );
}

#[test]
fn closing_shrinks_the_height_smoothly_with_no_empty_box() {
    let mut shot = shot(true);
    click_header(&mut shot);
    let tops = run(&mut shot, 14);
    assert!(
        tops.windows(2).all(|pair| pair[1] <= pair[0]),
        "never grows: {tops:?}"
    );
    assert!(
        tops.iter()
            .any(|top| *top > HEADER + 1.0 && *top < HEADER + BODY - 1.0)
    );
    assert_eq!(*tops.last().unwrap(), HEADER);
    assert!(
        tops.windows(2).all(|pair| pair[0] - pair[1] < BODY / 3.0),
        "no jump: {tops:?}"
    );
}

#[test]
fn heights_at_the_start_middle_and_end_differ_in_order() {
    let mut shot = shot(true);
    let start = marker_top(&mut shot);
    click_header(&mut shot);
    let tops = run(&mut shot, 14);
    let middle = tops[tops.len() / 4];
    let end = *tops.last().unwrap();
    assert!(start > middle && middle > end, "{start} > {middle} > {end}");
}

#[test]
fn turning_a_close_around_continues_from_the_current_height() {
    let mut shot = shot(true);
    click_header(&mut shot);
    let closing = run(&mut shot, 4);
    let turned_at = *closing.last().unwrap();
    assert!(
        turned_at < HEADER + BODY && turned_at > HEADER,
        "{turned_at}"
    );
    click_header(&mut shot);
    let opening = run(&mut shot, 14);
    // The first frame after the turn is next to where it was, not at either end.
    assert!(
        (opening[0] - turned_at).abs() < BODY / 3.0,
        "turned at {turned_at}, next frame {}",
        opening[0]
    );
    assert!(
        opening.windows(2).all(|pair| pair[1] >= pair[0]),
        "grows again: {opening:?}"
    );
    assert_eq!(*opening.last().unwrap(), HEADER + BODY);
}

#[test]
fn the_height_curve_is_linear_in_progress_and_clamped() {
    assert_eq!(reveal_height(100.0, 0.0), 0.0);
    assert_eq!(reveal_height(100.0, 0.5), 50.0);
    assert_eq!(reveal_height(100.0, 1.0), 100.0);
    assert_eq!(reveal_height(100.0, 1.4), 100.0);
    assert_eq!(reveal_height(100.0, -0.4), 0.0);
    assert_eq!(reveal_height(-5.0, 0.5), 0.0);
}

#[test]
fn the_layers_fade_in_late_and_settle_in_place() {
    assert_eq!(reveal_layers(0.0), (0.0, -REVEAL_LIFT));
    assert_eq!(reveal_layers(1.0), (1.0, 0.0));
    let mut last = reveal_layers(0.0);
    for step in 1..=20 {
        let now = reveal_layers(step as f32 / 20.0);
        assert!(now.0 >= last.0 && now.1 >= last.1, "{last:?} -> {now:?}");
        last = now;
    }
    // The box is already moving before the first rows show.
    assert_eq!(reveal_layers(0.2).0, 0.0);
}

#[test]
fn a_settled_open_reveal_is_auto_sized_and_a_moving_one_is_measured() {
    let measured = Some(80.0);
    assert!(matches!(reveal_size(true, 1.0, measured, false), s if s == Size::auto()));
    assert!(matches!(reveal_size(true, 0.5, measured, false), s if s == Size::px(40.0)));
    assert!(matches!(reveal_size(false, 0.0, measured, false), s if s == Size::px(0.0)));
    // Not measured yet: an open one shows whole, a closed or lazy one waits.
    assert!(matches!(reveal_size(true, 0.5, None, false), s if s == Size::auto()));
    assert!(matches!(reveal_size(true, 0.5, None, true), s if s == Size::px(0.0)));
    assert!(matches!(reveal_size(false, 0.0, None, false), s if s == Size::px(0.0)));
}

/// An expander row followed by the marker box, so the marker's top edge is
/// the bottom of the expander.
#[derive(PartialEq, Clone, Copy)]
struct ExpanderScene {
    start_open: bool,
}

impl Component for ExpanderScene {
    fn render(&self) -> impl IntoElement {
        let tokens = provide_tokens();
        rect()
            .expanded()
            .tw(&tokens, &[flex_col()])
            .child(
                crate::rows::expander_row(
                    "Advanced",
                    vec![
                        crate::rows::row("Option one").into(),
                        crate::rows::row("Option two").into(),
                    ],
                )
                .expanded(self.start_open),
            )
            .child(
                rect()
                    .width(Size::fill())
                    .height(Size::px(MARKER))
                    .tw(&tokens, &[bg(Paint::Accent)]),
            )
    }
}

fn expander(start_open: bool) -> Snapshot {
    let mut shot = Snapshot::new(move || ExpanderScene { start_open }.into(), SIZE);
    shot.settle(Duration::from_millis(100));
    shot.use_manual_time();
    shot
}

#[test]
fn an_expander_closes_by_animating_its_height_with_no_empty_box() {
    let mut shot = expander(true);
    let open = marker_top(&mut shot);
    click_header_at(&mut shot, 20.0);
    let tops = run(&mut shot, 14);
    let closed = *tops.last().unwrap();
    assert!(closed < open, "{closed} < {open}");
    assert!(tops.windows(2).all(|pair| pair[1] <= pair[0]), "{tops:?}");
    assert!(
        tops.iter()
            .any(|top| *top < open - 2.0 && *top > closed + 2.0),
        "the edge passes between the two heights: {tops:?}"
    );
    // The first frame has already started to close.
    assert!(tops[2] < open, "{tops:?}");
}

#[test]
fn an_expander_opens_and_stays_open_at_its_full_height() {
    let mut shot = expander(false);
    let closed = marker_top(&mut shot);
    click_header_at(&mut shot, 20.0);
    let tops = run(&mut shot, 14);
    assert!(tops.windows(2).all(|pair| pair[1] >= pair[0]), "{tops:?}");
    let open = *tops.last().unwrap();
    assert!(open > closed + 60.0, "{closed} -> {open}");
}

fn click_header_at(shot: &mut Snapshot, y: f32) {
    shot.click(50.0, y);
}

// Frame strips for the record: `BINGUX_FRAME_DIR=/some/dir cargo test --lib
// --features testing frame_strips -- --ignored` writes one PNG per 16 ms frame
// of each motion, named `<scene>-<frame>.png`.
mod strips {
    use std::collections::HashSet;
    use std::path::PathBuf;

    use super::*;
    use crate::controls::{TreeNode, tree_view};
    use crate::group::Group;
    use crate::rows::{expander_row, row};

    const DESKTOP: (f32, f32) = (520.0, 360.0);
    const PHONE: (f32, f32) = (390.0, 800.0);

    #[derive(PartialEq, Clone, Copy)]
    enum Kind {
        Expander,
        Nested,
        Tree,
    }

    #[derive(PartialEq, Clone, Copy)]
    struct Strip {
        kind: Kind,
        open: bool,
    }

    impl Component for Strip {
        fn render(&self) -> impl IntoElement {
            let tokens = provide_tokens();
            let start = self.open;
            let mut open = use_state(move || start);
            let body: Element = match self.kind {
                Kind::Expander => Group::titled("Closed, open it")
                    .rows(vec![
                        expander_row(
                            "Advanced",
                            vec![row("Option one").into(), row("Option two").into()],
                        )
                        .subtitle("Press to reveal two rows")
                        .expanded(start)
                        .into(),
                        row("Another setting").into(),
                    ])
                    .into(),
                Kind::Nested => Group::titled("Hardware")
                    .rows(vec![
                        row("Cloned MAC address")
                            .value("Address")
                            .on_press(move |_| open.set(!open()))
                            .nested(
                                open(),
                                vec![row("MAC address").mono_value("02:1A:2B:3C:4D:5E").into()],
                            )
                            .into(),
                        row("MTU").value("Automatic").into(),
                    ])
                    .into(),
                Kind::Tree => {
                    let expanded = use_state(move || {
                        if start {
                            HashSet::from([1_u64])
                        } else {
                            HashSet::new()
                        }
                    });
                    let selected = use_state(|| None::<u64>);
                    let mut root = TreeNode::new(1, "Container");
                    root.children = (10..14)
                        .map(|id| TreeNode::new(id, format!("Child {}", id - 9)))
                        .collect();
                    tree_view(vec![root, TreeNode::new(2, "Sibling")], expanded, selected).into()
                }
            };
            rect()
                .expanded()
                .tw(&tokens, &[p(S4)])
                .child(crate::shell::OverlayHost::new(body))
        }
    }

    fn dir() -> Option<PathBuf> {
        std::env::var_os("BINGUX_FRAME_DIR").map(PathBuf::from)
    }

    /// Mount `scene`, click at `at`, and save `frames` frames (the first is
    /// the state before the click). `turn` clicks again after that many frames.
    fn record(
        name: &str,
        scene: Strip,
        size: (f32, f32),
        at: (f32, f32),
        frames: usize,
        turn: Option<usize>,
    ) {
        let Some(dir) = dir() else { return };
        let mut shot = Snapshot::new(move || scene.into(), size);
        shot.settle(Duration::from_millis(200));
        shot.save(dir.join(format!("{name}-00.png")));
        shot.click(at.0, at.1);
        for index in 1..=frames {
            if turn == Some(index) {
                shot.click(at.0, at.1);
            }
            shot.settle(FRAME);
            shot.save(dir.join(format!("{name}-{index:02}.png")));
        }
    }

    #[test]
    #[ignore = "writes frame strips when BINGUX_FRAME_DIR is set"]
    fn frame_strips() {
        let desktop = |size: (f32, f32)| (size.0 / 2.0, 16.0 + 28.0 + 24.0);
        for (label, size) in [("desktop", DESKTOP), ("phone", PHONE)] {
            let at = desktop(size);
            record(
                &format!("expander-close-{label}"),
                Strip {
                    kind: Kind::Expander,
                    open: true,
                },
                size,
                at,
                14,
                None,
            );
            record(
                &format!("expander-open-{label}"),
                Strip {
                    kind: Kind::Expander,
                    open: false,
                },
                size,
                at,
                14,
                None,
            );
            record(
                &format!("nested-open-{label}"),
                Strip {
                    kind: Kind::Nested,
                    open: false,
                },
                size,
                at,
                14,
                None,
            );
        }
        record(
            "expander-interrupted",
            Strip {
                kind: Kind::Expander,
                open: true,
            },
            DESKTOP,
            desktop(DESKTOP),
            16,
            Some(5),
        );
        // The chevron of the first row.
        for (label, size) in [("desktop", DESKTOP), ("phone", PHONE)] {
            record(
                &format!("tree-expand-{label}"),
                Strip {
                    kind: Kind::Tree,
                    open: false,
                },
                size,
                (16.0 + 4.0 + 12.0, 16.0 + 14.0),
                14,
                None,
            );
        }
    }
}

/// A crossfade whose child is swapped while it is still fading: every child goes on from the opacity it was drawn at.
mod crossfades {
    use super::*;

    fn child(width: f32) -> Element {
        rect().width(Size::px(width)).height(Size::px(10.0)).into()
    }

    /// The opacities of the shown child and of the leaving ones at `progress`, and what that leaves for the next swap.
    fn at(fades: &mut Fades, progress: f32) -> (f32, Vec<f32>) {
        let (shown, leaving) = fades.drawn_at(progress);
        (
            shown,
            leaving.into_iter().map(|(_, opacity)| opacity).collect(),
        )
    }

    fn fades(first: &Element) -> Fades {
        Fades {
            shown: first.clone(),
            leaving: Vec::new(),
            drawn_shown: 1.0,
            drawn_leaving: Vec::new(),
            swaps: 0,
            hold: (0.0, 0.0),
        }
    }

    #[test]
    fn a_swap_fades_the_old_child_out_as_the_new_one_comes_in() {
        let (a, b) = (child(10.0), child(20.0));
        let mut fades = fades(&a);
        fades.swap(&b, (10.0, 10.0));
        assert_eq!(at(&mut fades, 0.0), (0.0, vec![1.0]));
        assert_eq!(at(&mut fades, 0.25), (0.25, vec![0.75]));
        assert_eq!(at(&mut fades, 1.0), (1.0, vec![]));
        assert_eq!(fades.hold, (0.0, 0.0), "the held size is let go at the end");
    }

    #[test]
    fn a_child_that_comes_mid_swap_goes_on_from_every_opacity_on_screen() {
        let (a, b, c) = (child(10.0), child(20.0), child(30.0));
        let mut fades = fades(&a);
        fades.swap(&b, (10.0, 10.0));
        // Drawn 40% of the way: b at 0.4, a at 0.6.
        let before = at(&mut fades, 0.4);
        assert_eq!(before.0, 0.4);
        fades.swap(&c, (20.0, 10.0));
        // The instant c comes: c is nothing, b is as drawn, a is as drawn.
        let after = at(&mut fades, 0.0);
        assert_eq!(after.0, 0.0);
        assert_eq!(after.1.len(), 2);
        assert!(
            (after.1[0] - 0.6).abs() < 1e-6,
            "a goes on from 0.6: {after:?}"
        );
        assert!(
            (after.1[1] - 0.4).abs() < 1e-6,
            "b goes on from 0.4: {after:?}"
        );
        // Both go down from where they were, c comes up, and the sum of what is drawn never jumps.
        let half = at(&mut fades, 0.5);
        assert!((half.1[0] - 0.3).abs() < 1e-6 && (half.1[1] - 0.2).abs() < 1e-6);
        assert_eq!(half.0, 0.5);
        assert_eq!(at(&mut fades, 1.0), (1.0, vec![]));
    }

    #[test]
    fn a_child_that_goes_back_while_it_fades_in_comes_in_from_where_it_was() {
        let (a, b) = (child(10.0), child(20.0));
        let mut fades = fades(&a);
        fades.swap(&b, (10.0, 10.0));
        at(&mut fades, 0.5);
        // a is asked for again at half: it fades in from nothing, b leaves from its 0.5, and nothing already drawn jumps (a's own
        // 0.5 leaves with it).
        fades.swap(&a, (20.0, 10.0));
        let now = at(&mut fades, 0.0);
        assert_eq!(now.0, 0.0);
        assert!(
            now.1.iter().all(|opacity| *opacity <= 0.5 + 1e-6),
            "{now:?}"
        );
    }
}

/// What is inside an element with an opacity is faded as one picture: where two children overlap, the one over the other shows
/// the other through the fade only once.
mod group_opacity {
    use super::*;
    use freya::engine::prelude::{SkData, SkImage, raster_n32_premul};

    #[derive(PartialEq, Clone, Copy)]
    struct Cards;

    impl Component for Cards {
        fn render(&self) -> impl IntoElement {
            let _tokens = provide_tokens();
            rect().expanded().background(Color::WHITE).child(
                rect()
                    .width(Size::px(100.0))
                    .height(Size::px(100.0))
                    .opacity(0.5)
                    .child(
                        rect()
                            .width(Size::px(100.0))
                            .height(Size::px(100.0))
                            .background(Color::from_rgb(255, 0, 0)),
                    )
                    .child(
                        rect()
                            .position(Position::new_absolute().top(25.0).left(25.0))
                            .width(Size::px(50.0))
                            .height(Size::px(50.0))
                            .background(Color::from_rgb(0, 0, 255)),
                    ),
            )
        }
    }

    /// A card that fades with a shadow around what is inside it, which reaches out past the card.
    #[derive(PartialEq, Clone, Copy)]
    struct Shadowed;

    impl Component for Shadowed {
        fn render(&self) -> impl IntoElement {
            let _tokens = provide_tokens();
            rect()
                .expanded()
                .background(Color::WHITE)
                .padding(60.0)
                .child(
                    rect()
                        .width(Size::px(40.0))
                        .height(Size::px(40.0))
                        .opacity(0.5)
                        .child(
                            rect()
                                .width(Size::px(40.0))
                                .height(Size::px(40.0))
                                .background(Color::BLACK)
                                .shadow(
                                    Shadow::new()
                                        .position(ShadowPosition::Normal)
                                        .blur(0.0)
                                        .spread(20.0)
                                        .color(Color::BLACK),
                                ),
                        ),
                )
        }
    }

    fn pixel(png: &[u8], x: usize, y: usize) -> [u8; 3] {
        let image = SkImage::from_encoded(SkData::new_copy(png)).expect("the frame decodes");
        let mut surface =
            raster_n32_premul((image.width(), image.height())).expect("a surface to read from");
        surface.canvas().draw_image(&image, (0, 0), None);
        let info = surface.canvas().image_info();
        let row = info.min_row_bytes();
        let mut bytes = vec![0u8; info.compute_byte_size(row)];
        assert!(surface.canvas().read_pixels(&info, &mut bytes, row, (0, 0)));
        let at = y * row + x * 4;
        [bytes[at + 2], bytes[at + 1], bytes[at]]
    }

    #[test]
    fn a_child_over_another_in_a_faded_card_is_faded_once() {
        let mut shot = Snapshot::new(|| Cards.into(), (200.0, 200.0));
        shot.settle(Duration::from_millis(100));
        let png = shot.runner().render();
        let near =
            |got: [u8; 3], want: [u8; 3]| got.iter().zip(want).all(|(g, w)| g.abs_diff(w) <= 3);
        assert!(
            near(pixel(&png, 10, 10), [255, 127, 127]),
            "red at half: {:?}",
            pixel(&png, 10, 10)
        );
        // Blue over red, the whole card at half over white: half blue and half white. Faded one by one, the blue would show a
        // quarter of the red through it.
        assert!(
            near(pixel(&png, 50, 50), [127, 127, 255]),
            "blue at half: {:?}",
            pixel(&png, 50, 50)
        );
    }

    #[test]
    fn a_shadow_that_reaches_past_a_faded_card_is_in_the_group() {
        let mut shot = Snapshot::new(|| Shadowed.into(), (200.0, 200.0));
        shot.settle(Duration::from_millis(100));
        let png = shot.runner().render();
        let near =
            |got: [u8; 3], want: [u8; 3]| got.iter().zip(want).all(|(g, w)| g.abs_diff(w) <= 3);
        // The card is (60, 60) to (100, 100); the shadow goes 20 px past it. Ten pixels outside the card is shadow at half.
        assert!(
            near(pixel(&png, 50, 80), [127, 127, 127]),
            "shadow outside the card, at half: {:?}",
            pixel(&png, 50, 80)
        );
        assert!(
            near(pixel(&png, 80, 80), [127, 127, 127]),
            "inside the card, at half: {:?}",
            pixel(&png, 80, 80)
        );
        assert!(
            near(pixel(&png, 30, 80), [255, 255, 255]),
            "past the shadow: {:?}",
            pixel(&png, 30, 80)
        );
    }
}

/// The motion runs on time, not on frames: a frame that takes longer than the others lands where the curve is at the time it
/// ends, and a motion lasts its time on the clock however many frames it is drawn in.
mod time_true {
    use super::*;

    /// How long the reveal takes (`MOVE_MS`, before reduced motion).
    const MOTION_MS: f32 = MOVE_MS as f32;

    /// The share of the reveal's height at `elapsed` of its motion: the quad out curve.
    fn share(elapsed: Duration) -> f32 {
        let done = (elapsed.as_secs_f32() * 1000.0 / MOTION_MS).min(1.0);
        1.0 - (1.0 - done) * (1.0 - done)
    }

    /// Presses the header of a closed reveal and draws frames until it has moved: the frame the motion counts from is the one
    /// before, so the motion has gone on for one frame now. Returns what it has gone on for.
    fn begin(shot: &mut Snapshot) -> Duration {
        click_header(shot);
        for _ in 0..8 {
            if frame(shot, FRAME) > HEADER + 0.01 {
                return FRAME;
            }
        }
        panic!("the reveal did not start to open");
    }

    fn assert_near(top: f32, elapsed: Duration, what: &str) {
        let want = HEADER + BODY * share(elapsed);
        assert!(
            (top - want).abs() < 1.5,
            "{what}: the edge is at {top}, the curve says {want} at {elapsed:?}"
        );
    }

    #[test]
    fn a_frame_of_60_hz_lands_on_the_curve() {
        let mut shot = shot(false);
        let mut elapsed = begin(&mut shot);
        for number in 0..4 {
            elapsed += FRAME;
            assert_near(frame(&mut shot, FRAME), elapsed, &format!("frame {number}"));
        }
    }

    #[test]
    fn a_slow_frame_skips_ahead_to_the_curve_at_the_time_it_ends() {
        let mut shot = shot(false);
        let mut elapsed = begin(&mut shot);
        // 60 ms is longer than any one tick may count in a capped clock: the edge must still be where 60 ms more puts it.
        elapsed += Duration::from_millis(60);
        assert_near(
            frame(&mut shot, Duration::from_millis(60)),
            elapsed,
            "a frame of 60 ms",
        );
        elapsed += Duration::from_millis(30);
        assert_near(
            frame(&mut shot, Duration::from_millis(30)),
            elapsed,
            "a frame of 30 ms",
        );
    }

    #[test]
    fn a_frame_of_170_ms_ends_the_motion() {
        let mut shot = shot(false);
        begin(&mut shot);
        let top = frame(&mut shot, Duration::from_millis(170));
        assert_eq!(top, HEADER + BODY, "170 ms is longer than the motion");
    }

    #[test]
    fn a_motion_lasts_its_time_on_the_clock_whatever_the_frames() {
        // 50 ms frames: the motion is 160 ms long and has counted one frame of 60 Hz already, so three more end it.
        let mut shot = shot(false);
        begin(&mut shot);
        let tops: Vec<f32> = (0..3)
            .map(|_| frame(&mut shot, Duration::from_millis(50)))
            .collect();
        assert_eq!(
            *tops.last().unwrap(),
            HEADER + BODY,
            "three frames of 50 ms end a motion of 160 ms: {tops:?}"
        );
    }

    #[test]
    fn the_speed_of_the_clock_scales_the_time_and_skipping_ahead_keeps_it_true() {
        // A clock at half speed: a frame of 60 ms is 30 ms of motion, and is not cut to the frame of a fast clock.
        let mut shot = shot(false);
        let mut elapsed = begin(&mut shot);
        shot.runner().animation_clock().set_speed(0.5);
        elapsed += Duration::from_millis(30);
        assert_near(
            frame(&mut shot, Duration::from_millis(60)),
            elapsed,
            "a frame of 60 ms at half speed",
        );
    }
}
