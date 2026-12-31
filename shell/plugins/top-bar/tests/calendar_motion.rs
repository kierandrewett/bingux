//! The calendar's month slide, drawn by the embed host frame by frame: when the month changes the old grid leaves sideways
//! and dims while the new one arrives from the same side over 240 ms (`CalendarPopup.qml`: `monthMotion`, `calendarPageMotion`).
//! The frames are taken one after the other from the embed root on the animation clock's manual time, so what is checked is the
//! plugin's animation and not a compositor's pace, and the number of frames, not the time they took, says how long the slide is.

use std::time::{Duration, Instant};

mod common;
use common::Calendar;

/// The grid's rows of the popup (the month card's weekday names and six rows of days sit below the headings).
const GRID: std::ops::Range<usize> = 168..400;

/// The grid's pixels as the last frame drew them.
fn grid(calendar: &Calendar) -> Vec<u8> {
    let (width, _) = calendar.size();
    let row = width * 4;
    calendar.pixels[GRID.start * row..GRID.end * row].to_vec()
}

/// How many pixels of two frames of the grid differ by more than 8 in a channel, as a fraction of the grid.
fn changed(a: &[u8], b: &[u8]) -> f64 {
    let pixels = a.len() / 4;
    let differing = a
        .as_chunks::<4>()
        .0
        .iter()
        .zip(b.as_chunks::<4>().0)
        .filter(|(a, b)| {
            a.iter()
                .zip(b.iter())
                .take(3)
                .any(|(a, b)| a.abs_diff(*b) > 8)
        })
        .count();
    differing as f64 / pixels as f64
}

/// How many frames are drawn, 40 ms apart, from the change of month.
const FRAMES: usize = 40;

#[test]
fn the_grid_slides_to_the_next_month_and_is_drawn_part_way_on_the_way() {
    let mut calendar = Calendar::new();
    let before = grid(&calendar);
    let mut view = calendar.model.calendar;
    view.write().shift_month(1);
    // The animation's clock stands on manual time and moves one frame at 60 Hz for each frame drawn, so what is counted is frames
    // and not milliseconds, however busy the machine is. The first frame counts for nothing.
    let clock = calendar.root.animation_clock();
    clock.use_manual_time();
    let mut frames = Vec::with_capacity(FRAMES);
    for _ in 0..FRAMES {
        clock.advance(Duration::from_micros(16_667));
        calendar.root.tick(Instant::now());
        calendar.root.render(&mut calendar.pixels);
        frames.push(grid(&calendar));
    }
    calendar.settle();
    let after = grid(&calendar);
    let month = changed(&before, &after);
    assert!(month > 0.03, "the month changed ({month:.4} of the grid)");
    let report: String = frames
        .iter()
        .enumerate()
        .map(|(number, frame)| {
            format!(
                "frame {number}: {:.4} from the start, {:.4} from the end\n",
                changed(&before, frame),
                changed(&after, frame)
            )
        })
        .collect();
    println!("{report}");
    // The first frame that is the settled month, and the frames before it that are neither month: a frame counts as part way when
    // it differs from both months in at least 0.03 of the grid's pixels, two thirds of what the months differ by.
    let landed = frames
        .iter()
        .position(|frame| changed(&after, frame) == 0.0)
        .unwrap_or(FRAMES);
    let part_way = frames[..landed]
        .iter()
        .filter(|frame| changed(&before, frame) > 0.03 && changed(&after, frame) > 0.03)
        .count();
    assert!(
        part_way >= 8,
        "frames drawn part way through the slide:\n{report}"
    );
    // 240 ms is fourteen frames of 16.7 ms and a part: with the first frame that counts for nothing, the grid lands on the sixteenth.
    assert!(
        (14..=18).contains(&landed),
        "the grid landed on frame {landed}, not about the sixteenth (240 ms):\n{report}"
    );
}
