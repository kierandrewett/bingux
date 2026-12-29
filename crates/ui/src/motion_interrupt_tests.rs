//! A motion that is turned round, or sent somewhere else, while it moves goes on from what is on screen: from the value that was
//! drawn, never from its start or its end. Every retargeting primitive of the design system's motion is asked the same: the
//! `use_tween*` helpers, `use_presence` and the scroll spring a mouse wheel's notch drives (`reveal`, `crossfade` and `slide_pages`
//! have tests of their own beside them).
//!
//! The animation clock stands on its manual time, one frame of 60 Hz at a time, so what a test reads is what the motion does and
//! not what the machine is doing.

use std::cell::Cell;
use std::time::Duration;

use freya::prelude::*;

use super::*;
use crate::snapshot::Snapshot;
use crate::theme::provide_tokens;

const FRAME: Duration = Duration::from_micros(16_667);
const SIZE: (f32, f32) = (300.0, 300.0);
/// How long every motion under test runs, before reduced motion.
const MS: u64 = 300;
/// The header that is pressed to send the motion up or down.
const HEADER: f32 = 40.0;

thread_local! {
    /// The value the scene drew last.
    static SHOWN: Cell<f32> = const { Cell::new(f32::NAN) };
}

/// The motions that run from one value to another and are retargeted by a new target.
#[derive(PartialEq, Clone, Copy, Debug)]
enum Primitive {
    Tween,
    TweenFrom,
    TweenCurve,
    TweenWith,
    TweenEasedIn,
    TweenEasedInOut,
    Presence,
}

const ALL: [Primitive; 7] = [
    Primitive::Tween,
    Primitive::TweenFrom,
    Primitive::TweenCurve,
    Primitive::TweenWith,
    Primitive::TweenEasedIn,
    Primitive::TweenEasedInOut,
    Primitive::Presence,
];

/// One primitive, sent to 1 and back to 0 by pressing the header.
#[derive(PartialEq, Clone, Copy)]
struct Scene(Primitive);

impl Component for Scene {
    fn render(&self) -> impl IntoElement {
        let tokens = provide_tokens();
        let mut up = use_state(|| false);
        let target = if up() { 1.0 } else { 0.0 };
        let ms = tokens.motion(MS);
        let value = match self.0 {
            Primitive::Tween => use_tween(target, ms),
            Primitive::TweenFrom => use_tween_from(0.0, target, ms),
            Primitive::TweenCurve => use_tween_curve(target, ms, crate::style::Curve::OutCubic),
            Primitive::TweenWith => use_tween_with(0.0, target, ms, Function::Cubic),
            Primitive::TweenEasedIn => use_tween_eased(0.0, target, ms, Function::Cubic, Ease::In),
            Primitive::TweenEasedInOut => {
                use_tween_eased(0.0, target, ms, Function::Quad, Ease::InOut)
            }
            Primitive::Presence => use_presence(up(), ms, || {}),
        };
        SHOWN.set(value);
        rect().expanded().child(
            rect()
                .width(Size::fill())
                .height(Size::px(HEADER))
                .on_press(move |_| up.set(!up())),
        )
    }
}

fn start(primitive: Primitive) -> Snapshot {
    SHOWN.set(f32::NAN);
    let mut shot = Snapshot::new(move || Scene(primitive).into(), SIZE);
    shot.settle(Duration::from_millis(100));
    shot.use_manual_time();
    shot
}

fn press(shot: &mut Snapshot) {
    shot.click(50.0, HEADER / 2.0);
}

/// Draws frames until the value is at least `at`, and returns it.
fn until(shot: &mut Snapshot, at: f32) -> f32 {
    for _ in 0..60 {
        shot.frame(FRAME);
        if SHOWN.get() >= at {
            return SHOWN.get();
        }
    }
    panic!("the value never reached {at}: it is {}", SHOWN.get());
}

/// The value after each of `frames` more frames, starting with the value now.
fn path(shot: &mut Snapshot, frames: usize) -> Vec<f32> {
    let mut seen = vec![SHOWN.get()];
    for _ in 0..frames {
        shot.frame(FRAME);
        seen.push(SHOWN.get());
    }
    seen
}

#[test]
fn every_tween_turned_round_half_way_goes_on_from_the_value_on_screen() {
    for primitive in ALL {
        let mut shot = start(primitive);
        press(&mut shot);
        let turned = until(&mut shot, 0.45);
        assert!(
            turned < 1.0,
            "{primitive:?} was turned round before it ended"
        );
        press(&mut shot);
        let at_the_turn = SHOWN.get();
        assert!(
            (at_the_turn - turned).abs() < 0.02,
            "{primitive:?} jumped from {turned} to {at_the_turn} as it was turned round"
        );
        let back = path(&mut shot, 40);
        assert!(
            back.windows(2).all(|pair| pair[1] <= pair[0] + 1e-4),
            "{primitive:?} goes back down without a rise: {back:?}"
        );
        assert!(
            back.iter().all(|value| *value <= turned + 1e-3),
            "{primitive:?} never goes above where it was turned: {back:?}"
        );
        assert!(
            back[0] - back[1] < 0.5,
            "{primitive:?} does not jump to the end in its first frame: {back:?}"
        );
        assert_eq!(
            *back.last().unwrap(),
            0.0,
            "{primitive:?} ends at its target"
        );
    }
}

#[test]
fn every_tween_sent_up_again_goes_on_from_the_value_on_screen_each_time() {
    for primitive in ALL {
        let mut shot = start(primitive);
        press(&mut shot);
        let first = until(&mut shot, 0.3);
        press(&mut shot);
        assert!(
            (SHOWN.get() - first).abs() < 0.02,
            "{primitive:?} jumped at the first turn: {first} then {}",
            SHOWN.get()
        );
        // A few frames down, then up again before it has come back far.
        let mut seen = path(&mut shot, 3);
        let second = *seen.last().unwrap();
        assert!(second < first, "{primitive:?} went back down: {seen:?}");
        press(&mut shot);
        assert!(
            (SHOWN.get() - second).abs() < 0.02,
            "{primitive:?} jumped at the second turn: {second} then {}",
            SHOWN.get()
        );
        seen.extend(path(&mut shot, 60));
        assert!(
            seen.iter()
                .all(|value| (-1e-4..=1.0 + 1e-4).contains(value)),
            "{primitive:?} stays between its ends: {seen:?}"
        );
        assert_eq!(
            *seen.last().unwrap(),
            1.0,
            "{primitive:?} ends at its target"
        );
        let rise = &seen[seen.len() - 61..];
        assert!(
            rise.windows(2).all(|pair| pair[1] >= pair[0] - 1e-4),
            "{primitive:?} rises without a dip once it is sent up again: {rise:?}"
        );
    }
}

#[test]
fn every_tween_turned_round_on_the_frame_it_began_does_not_move() {
    for primitive in ALL {
        let mut shot = start(primitive);
        press(&mut shot);
        press(&mut shot);
        let seen = path(&mut shot, 30);
        assert!(
            seen.iter().all(|value| value.abs() < 0.02),
            "{primitive:?} stays where it began when it is sent back at once: {seen:?}"
        );
    }
}

/// A scroll view with a marker at the top of its content: the marker's place is how far the view has scrolled. A mouse wheel's notch
/// ([`Snapshot::wheel_notch`]) sends the view gliding on its spring.
mod scrolling {
    use super::*;

    const VIEW: f32 = 300.0;
    const MARKER: f32 = 7.0;
    /// Where the wheel turns: over the view.
    const AT: (f32, f32) = (150.0, 150.0);
    /// What one notch moves the view by.
    const NOTCH: f32 = 120.0;

    #[derive(PartialEq, Clone, Copy)]
    struct Scrolled;

    impl Component for Scrolled {
        fn render(&self) -> impl IntoElement {
            let _tokens = provide_tokens();
            rect().expanded().child(
                ScrollView::new()
                    .width(Size::fill())
                    .height(Size::px(VIEW))
                    .child(
                        rect()
                            .width(Size::fill())
                            .height(Size::px(6000.0))
                            .child(rect().width(Size::px(50.0)).height(Size::px(MARKER))),
                    ),
            )
        }
    }

    /// The marker's top edge now.
    fn marker(shot: &mut Snapshot) -> f32 {
        shot.runner()
            .find_many(|node, _| {
                let area = node.layout().area;
                ((area.width() - 50.0).abs() < 0.01 && (area.height() - MARKER).abs() < 0.01)
                    .then(|| area.min_y())
            })
            .first()
            .copied()
            .expect("the marker")
    }

    /// A view at rest on the manual time, and where its marker rests.
    fn start() -> (Snapshot, f32) {
        let mut shot = Snapshot::new(|| Scrolled.into(), SIZE);
        shot.settle(Duration::from_millis(200));
        shot.use_manual_time();
        let top = marker(&mut shot);
        (shot, top)
    }

    /// How far the view has scrolled down from where it rests at `top`.
    fn offset(shot: &mut Snapshot, top: f32) -> f32 {
        top - marker(shot)
    }

    /// A notch down (`+`) or up (`-`), then the offset after each of `frames` frames, starting with the offset at the notch.
    fn glide(shot: &mut Snapshot, top: f32, notch: f32, frames: usize) -> Vec<f32> {
        shot.wheel_notch(AT.0, AT.1, -notch);
        let mut seen = vec![offset(shot, top)];
        for _ in 0..frames {
            shot.frame(FRAME);
            seen.push(offset(shot, top));
        }
        seen
    }

    fn steps(seen: &[f32]) -> Vec<f32> {
        seen.windows(2).map(|pair| pair[1] - pair[0]).collect()
    }

    #[test]
    fn a_notch_glides_the_view_on_its_spring_not_in_one_jump() {
        let (mut shot, top) = start();
        let seen = glide(&mut shot, top, NOTCH, 40);
        assert!(
            seen[0].abs() < 0.01,
            "the view has not moved when the notch lands: {seen:?}"
        );
        assert!(
            seen[1] > 1.0 && seen[1] < NOTCH * 0.5,
            "it starts to glide in the first frame, not all at once: {seen:?}"
        );
        assert!(
            steps(&seen).iter().all(|step| *step >= 0.0),
            "and only goes down, with no overshoot: {seen:?}"
        );
        assert!(
            (seen.last().unwrap() - NOTCH).abs() < 1.0,
            "and lands on the notch's distance: {seen:?}"
        );
    }

    #[test]
    fn a_notch_the_same_way_while_the_view_glides_goes_on_from_its_place_and_speed() {
        let (mut shot, top) = start();
        let first = glide(&mut shot, top, NOTCH, 6);
        let before = *first.last().unwrap();
        let last_step = *steps(&first).last().unwrap();
        assert!(
            before > 1.0 && before < NOTCH,
            "the view is on its way: {first:?}"
        );
        assert!(last_step > 0.5, "and moving: {first:?}");
        // The second notch lands on a view that is on its way.
        let after = glide(&mut shot, top, NOTCH, 8);
        assert!(
            (after[0] - before).abs() < 1.0,
            "the view jumped from {before} to {} as the next notch came",
            after[0]
        );
        let steps = steps(&after);
        assert!(
            steps.iter().all(|step| *step > 0.0),
            "the view keeps moving the same way, never stopping or turning: {after:?}"
        );
        assert!(
            steps[0] >= last_step * 0.7,
            "the first step after the notch ({}) goes on at the speed it had ({last_step}): {after:?}",
            steps[0]
        );
        // It settles after both notches, and stays there.
        for _ in 0..120 {
            shot.frame(FRAME);
        }
        let settled = offset(&mut shot, top);
        assert!(
            (settled - 2.0 * NOTCH).abs() < 1.0,
            "both notches count: {settled}"
        );
        shot.frame(FRAME);
        assert!(
            (offset(&mut shot, top) - settled).abs() < 0.01,
            "and it stays there"
        );
    }

    #[test]
    fn a_notch_the_other_way_while_the_view_glides_turns_it_from_where_it_is() {
        let (mut shot, top) = start();
        let first = glide(&mut shot, top, NOTCH, 6);
        let before = *first.last().unwrap();
        assert!(before > 1.0 && before < NOTCH, "on its way: {first:?}");
        let back = glide(&mut shot, top, -NOTCH, 40);
        assert!(
            (back[0] - before).abs() < 1.0,
            "the view jumped from {before} to {} as the wheel turned round",
            back[0]
        );
        assert!(
            steps(&back).iter().all(|step| *step < 0.5),
            "it turns at once and goes back up, not on down first: {back:?}"
        );
        assert!(
            back.iter().all(|offset| *offset <= before + 1.0),
            "never further down than where it was turned: {back:?}"
        );
        assert!(
            back.last().unwrap().abs() < 1.0,
            "and ends where it began, the pending travel dropped: {back:?}"
        );
    }

    #[test]
    fn a_wheel_that_turns_every_frame_moves_the_view_on_without_a_jump() {
        let (mut shot, top) = start();
        let mut shown = 0.0;
        for notch in 0..30 {
            shot.wheel_notch(AT.0, AT.1, -NOTCH / 2.0);
            let at_the_notch = offset(&mut shot, top);
            assert!(
                (at_the_notch - shown).abs() < 1.0,
                "notch {notch}: the view jumped from {shown} to {at_the_notch}"
            );
            shot.frame(FRAME);
            let next = offset(&mut shot, top);
            assert!(
                next >= at_the_notch,
                "notch {notch}: the view went back from {at_the_notch} to {next} while the wheel kept going down"
            );
            shown = next;
        }
        assert!(
            shown > 10.0 * NOTCH / 2.0,
            "the view travels with the wheel: {shown}"
        );
    }

    #[test]
    fn a_long_frame_moves_the_spring_as_far_as_the_time_it_took() {
        // One frame of 200 ms moves a spring as far as twelve frames of 16.7 ms: the spring follows the clock, not the frames.
        let travel = |frames: &[Duration]| {
            let (mut shot, top) = start();
            shot.wheel_notch(AT.0, AT.1, -NOTCH);
            for by in frames {
                shot.frame(*by);
            }
            offset(&mut shot, top)
        };
        let steady = travel(&[FRAME; 13]);
        let slow = travel(&[FRAME, Duration::from_micros(16_667 * 12)]);
        assert!(
            (steady - slow).abs() < 0.05 * NOTCH + 1.0,
            "thirteen frames of 60 Hz take the view to {steady}, one frame of the same time to {slow}"
        );
    }
}
