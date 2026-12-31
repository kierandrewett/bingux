//! The slide frame by frame on the animation clock's manual time: a frame is 1/60 s of motion whatever the machine is doing.

use std::collections::BTreeMap;
use std::time::Duration;

use super::*;
use crate::snapshot::Snapshot;
use crate::style::*;
use crate::theme::provide_tokens;

const FRAME: Duration = Duration::from_micros(16_667);
const PAGE: f32 = 200.0;
const HEADER: f32 = 40.0;
/// The most a page moves in one frame: the out cubic is at its fastest, three times the average speed, at its start, and a
/// page that was arriving and is turned round to leave travels up to two page widths over the slide.
const MOST_PER_FRAME: f32 = 2.0 * PAGE * 3.0 * 16.667 / SLIDE_MS as f32 + 1.0;

/// A header that changes the page's key when pressed, and the page box under it. Page `k` holds a marker `10 + k` px high.
#[derive(PartialEq, Clone, Copy)]
struct Scene;

impl Component for Scene {
    fn render(&self) -> impl IntoElement {
        let tokens = provide_tokens();
        let mut key = use_state(|| 0_u64);
        let marker = rect()
            .width(Size::px(50.0))
            .height(Size::px(10.0 + key() as f32));
        rect()
            .expanded()
            .tw(&tokens, &[flex_col()])
            .child(
                rect()
                    .width(Size::fill())
                    .height(Size::px(HEADER))
                    .on_press(move |_| key.set(key() + 1)),
            )
            .child(
                rect().width(Size::px(PAGE)).child(slide_pages(
                    key(),
                    rect()
                        .width(Size::px(PAGE))
                        .height(Size::px(30.0))
                        .child(marker),
                )),
            )
    }
}

fn scene() -> Snapshot {
    let mut shot = Snapshot::new(|| Scene.into(), (400.0, 200.0));
    shot.settle(Duration::from_millis(100));
    shot.use_manual_time();
    shot
}

/// One frame of motion at 60 Hz: time moves on, the tick that ended the last frame is taken, and the tree is drawn again.
fn frame(shot: &mut Snapshot) {
    shot.frame(FRAME);
}

fn press(shot: &mut Snapshot) {
    shot.click(50.0, HEADER / 2.0);
}

/// Where each page's marker is, by page number.
fn pages(shot: &mut Snapshot) -> BTreeMap<u32, f32> {
    shot.runner()
        .find_many(|node, _| {
            let area = node.layout().area;
            ((area.width() - 50.0).abs() < 0.01 && (10.0..60.0).contains(&area.height()))
                .then(|| (area.height().round() as u32 - 10, area.min_x()))
        })
        .into_iter()
        .collect()
}

/// The out cubic's share at `elapsed` of the slide.
fn out_cubic(elapsed: Duration) -> f32 {
    let left = 1.0 - (elapsed.as_secs_f32() * 1000.0 / SLIDE_MS as f32).min(1.0);
    1.0 - left * left * left
}

/// Presses and draws frames until the new page has started to move. The frame that mounted it counts for nothing, so the
/// page's motion has gone on for one frame when it first moves. Returns what it has gone on for.
fn begin(shot: &mut Snapshot) -> Duration {
    press(shot);
    for _ in 0..8 {
        frame(shot);
        if pages(shot).get(&1).is_some_and(|x| *x < PAGE - 0.01) {
            return FRAME;
        }
    }
    panic!("the new page did not start to move");
}

/// The page that arrives and the page that leaves are where the curve puts them at `elapsed`.
fn assert_on_the_curve(shot: &mut Snapshot, elapsed: Duration, what: &str) {
    let share = out_cubic(elapsed);
    let at = pages(shot);
    let arriving = at.get(&1).copied().expect("the new page is drawn");
    assert!(
        (arriving - PAGE * (1.0 - share)).abs() < 3.0,
        "{what}: the new page is at {arriving}, the curve says {} at {elapsed:?}",
        PAGE * (1.0 - share)
    );
    if share < 1.0 {
        let leaving = at.get(&0).copied().expect("the old page is still drawn");
        assert!(
            (leaving + PAGE * share).abs() < 3.0,
            "{what}: the old page is at {leaving}, the curve says {} at {elapsed:?}",
            -PAGE * share
        );
    }
}

#[test]
fn a_slide_follows_the_out_cubic_frame_by_frame() {
    let mut shot = scene();
    let mut elapsed = begin(&mut shot);
    assert_on_the_curve(&mut shot, elapsed, "the first frame");
    for number in 1..=20_u32 {
        frame(&mut shot);
        elapsed += FRAME;
        assert_on_the_curve(&mut shot, elapsed, &format!("frame {number}"));
    }
    assert_eq!(pages(&mut shot), BTreeMap::from([(1, 0.0)]));
}

#[test]
fn a_frame_of_170_ms_lands_where_the_curve_is_170_ms_later() {
    let mut shot = scene();
    let elapsed = begin(&mut shot) + Duration::from_millis(170);
    shot.frame(Duration::from_millis(170));
    assert_on_the_curve(&mut shot, elapsed, "a frame of 170 ms");
}

#[test]
fn frames_of_100_ms_take_a_slide_as_long_as_its_time() {
    let mut shot = scene();
    let mut elapsed = begin(&mut shot);
    for number in 1..=3 {
        shot.frame(Duration::from_millis(100));
        elapsed += Duration::from_millis(100);
        assert_on_the_curve(&mut shot, elapsed, &format!("slow frame {number}"));
    }
    // 240 ms is over: 16 ms and three frames of 100 ms.
    assert_eq!(pages(&mut shot), BTreeMap::from([(1, 0.0)]));
}

/// A page that comes `after` frames into a slide: no page moves at the instant it comes, none moves further than the curve
/// allows in a frame after it, and the box ends showing the last page alone, in place.
fn interrupted(after: u32) {
    let mut shot = scene();
    press(&mut shot);
    for _ in 0..after {
        frame(&mut shot);
    }
    let before = pages(&mut shot);
    press(&mut shot);
    let now = pages(&mut shot);
    for (page, at) in &before {
        let was = now.get(page).unwrap_or_else(|| {
            panic!("page {page} vanished when the next page came: {before:?} then {now:?}")
        });
        assert!(
            (was - at).abs() < 0.6,
            "after {after} frames page {page} jumped from {at} to {was} when the next page came"
        );
    }
    assert!(
        (now[&2] - PAGE).abs() < 0.6,
        "the new page starts a page away: {now:?}"
    );
    let mut last = now;
    for number in 1..=40 {
        frame(&mut shot);
        let at = pages(&mut shot);
        for (page, x) in &at {
            if let Some(was) = last.get(page) {
                assert!(
                    (x - was).abs() <= MOST_PER_FRAME,
                    "after {after} frames, frame {number} after the next page: page {page} moved {} px in a frame",
                    x - was
                );
            }
        }
        last = at;
    }
    assert_eq!(
        last,
        BTreeMap::from([(2, 0.0)]),
        "the last page ends alone and in place"
    );
}

#[test]
fn a_page_that_comes_at_30_percent_of_a_slide_takes_every_page_on_from_where_it_is() {
    interrupted(4);
}

#[test]
fn a_page_that_comes_at_half_of_a_slide_takes_every_page_on_from_where_it_is() {
    interrupted(7);
}

#[test]
fn a_page_that_comes_at_70_percent_of_a_slide_takes_every_page_on_from_where_it_is() {
    interrupted(10);
}
