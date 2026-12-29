//! What each frame of the calendar's month slide costs and shows, one line a frame, when the host's frame loop drives the root as it
//! does in a session: `tick`, then `render` when `next_frame_due` says a frame is due, then a sleep until the next one. A
//! measurement and not a check, so it is ignored by default; run it in a release build with `--ignored --nocapture` and read the
//! `MOTIONFRAME` lines. `BINGUX_MEASURE_SCALE` sets the scale of the output the popup is drawn for (1 by default); with
//! `BINGUX_ANIM_LOG=FILE` the animation clock's steps go to `FILE` beside it, on the same clock as `mono_us`.

use std::time::{Duration, Instant};

use bingux_shell_host::timing::{mono_us, thread_cpu};

mod common;
use common::Calendar;

/// How long a switch is followed.
const FOLLOW: Duration = Duration::from_millis(700);

fn scale() -> f64 {
    std::env::var("BINGUX_MEASURE_SCALE")
        .ok()
        .and_then(|text| text.parse().ok())
        .unwrap_or(1.0)
}

#[test]
#[ignore = "a measurement"]
fn the_frames_of_a_month_switch_cost_and_come() {
    let mut calendar = Calendar::at_scale(scale());
    // A frame as a session paints it: without the second, whole paint that a test build makes to compare.
    calendar.root.set_paint_check(false);
    let (width, height) = calendar.root.pixel_size();
    eprintln!("MOTIONFRAME picture={width}x{height} scale={}", scale());
    let mut view = calendar.model.calendar;
    for (round, step) in [1, 1, -1, 1, -1, -1].into_iter().enumerate() {
        view.write().shift_month(step);
        let began = Instant::now();
        let mut last = began;
        while began.elapsed() < FOLLOW {
            let now = Instant::now();
            let cpu = thread_cpu();
            calendar.root.tick(now);
            let ticked = thread_cpu();
            let due = calendar.root.next_frame_due();
            if due.is_some_and(|due| due <= now + Duration::from_millis(2)) {
                let damage = calendar.root.render(&mut calendar.pixels);
                let painted = thread_cpu();
                let pixels: u64 = damage
                    .rects()
                    .iter()
                    .map(|rect| u64::from(rect[2]) * u64::from(rect[3]))
                    .sum();
                eprintln!(
                    "MOTIONFRAME round={round} mono_us={} t_ms={:.1} gap_ms={:.1} tick_us={} paint_us={} damage_px={pixels} rects={}",
                    mono_us(),
                    began.elapsed().as_secs_f64() * 1000.0,
                    last.elapsed().as_secs_f64() * 1000.0,
                    (ticked - cpu).as_micros(),
                    (painted - ticked).as_micros(),
                    damage.rects().len(),
                );
                last = Instant::now();
            }
            // The host's timer: milliseconds, and one more.
            let wait = calendar
                .root
                .next_frame_due()
                .map_or(Duration::from_millis(5), |due| {
                    due.saturating_duration_since(Instant::now())
                });
            std::thread::sleep(Duration::from_millis(wait.as_millis() as u64 + 1));
        }
        // Whatever is left of the motion settles before the next switch.
        calendar.settle();
    }
}
