//! What a frame of the calendar popup costs in the steady state: a hover, and the month slide. A measurement and not a check, so
//! it is ignored by default; run it with `--ignored --nocapture` in a release build and read the `PAINTCOST` lines. With
//! `BINGUX_UI_PAINT_WHOLE=1` every frame paints the whole tree, which is what a frame cost before a frame repainted only what
//! changed.

use std::time::Duration;

mod common;
use common::{Calendar, Costs};

/// Where the pointer goes over the popup, one after the other: across the month grid and the headings.
const STOPS: [(f32, f32); 12] = [
    (40.0, 40.0),
    (120.0, 200.0),
    (200.0, 240.0),
    (280.0, 280.0),
    (60.0, 320.0),
    (140.0, 200.0),
    (220.0, 360.0),
    (300.0, 240.0),
    (80.0, 280.0),
    (160.0, 320.0),
    (240.0, 200.0),
    (20.0, 100.0),
];

#[test]
#[ignore = "a measurement"]
fn the_frames_of_a_hover_and_of_the_month_slide_cost() {
    let mut calendar = Calendar::new();
    // What is measured is a frame as a session paints it: without the second, whole paint that a test build makes to compare.
    calendar.root.set_paint_check(false);
    let mut costs = Costs::default();
    for _round in 0..3 {
        for (x, y) in STOPS {
            calendar.root.pointer_move(x, y);
            for _ in 0..10 {
                costs.frame(&mut calendar.root, &mut calendar.pixels);
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }
    costs.report("calendar hover");
    let mut view = calendar.model.calendar;
    for step in [1, -1, 1, -1] {
        view.write().shift_month(step);
        for _ in 0..16 {
            costs.frame(&mut calendar.root, &mut calendar.pixels);
            std::thread::sleep(Duration::from_millis(40));
        }
    }
    costs.report("calendar month slide");
}
