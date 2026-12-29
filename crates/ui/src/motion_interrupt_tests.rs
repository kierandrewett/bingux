//! A motion that is turned round, or sent somewhere else, while it moves goes on from what is on screen: from the value that was
//! drawn, never from its start or its end. Every retargeting primitive of the design system's motion is asked the same: the
//! `use_tween*` helpers and `use_presence` (`reveal`, `crossfade` and `slide_pages` have tests of their own beside them).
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
