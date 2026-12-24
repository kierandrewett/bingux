//! What a frame of the first-login card costs in the steady state: a hover over its rows and its buttons, and the focus moving
//! between the buttons with Tab. A measurement and not a check, so it is ignored by default; run it with `--ignored --nocapture`
//! in a release build and read the `PAINTCOST` lines. With `BINGUX_UI_PAINT_WHOLE=1` every frame paints the whole tree, which is
//! what a frame cost before a frame repainted only what changed.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use bingux_shell_host::timing::thread_cpu;
use bingux_shell_window_tools::intro;
use bingux_ui::desktop::{desk_dialog, desktop_scope};
use bingux_ui::embed::{Appearance, EmbedRoot, KeyEvent};

/// The cost of the frames, in microseconds of the thread's CPU time.
#[derive(Default)]
struct Costs {
    tick: Vec<u64>,
    paint: Vec<u64>,
    /// The part of a painted frame that decides what to paint (recording the tree and comparing it with the last frame's record).
    plan: Vec<u64>,
}

impl Costs {
    fn frame(&mut self, root: &mut EmbedRoot, pixels: &mut [u8]) {
        bingux_ui::embed::time_frame_stages();
        let began = thread_cpu();
        root.tick(Instant::now());
        let ticked = thread_cpu();
        let shown = !root.render(pixels).is_empty();
        let painted = thread_cpu();
        self.tick.push((ticked - began).as_micros() as u64);
        for ms in bingux_ui::embed::take_frame_stages().plan_ms {
            self.plan.push((ms * 1000.0) as u64);
        }
        if shown {
            self.paint.push((painted - ticked).as_micros() as u64);
        }
    }

    fn report(&mut self, what: &str) {
        fn spread(values: &mut [u64]) -> String {
            values.sort_unstable();
            let mean = values.iter().sum::<u64>() / values.len().max(1) as u64;
            format!(
                "median={} mean={mean} max={}",
                values.get(values.len() / 2).copied().unwrap_or(0),
                values.last().copied().unwrap_or(0)
            )
        }
        eprintln!(
            "PAINTCOST {what}: painted_frames={} paint_us[{}] plan_us[{}] turns={} tick_us[{}]",
            self.paint.len(),
            spread(&mut self.paint),
            spread(&mut self.plan),
            self.tick.len(),
            spread(&mut self.tick),
        );
        self.tick.clear();
        self.paint.clear();
        self.plan.clear();
    }
}

#[test]
#[ignore = "a measurement"]
fn the_frames_of_a_hover_and_of_the_focus_moving_cost() {
    let measured = Rc::new(Cell::new((0.0_f32, 0.0_f32)));
    let report = Rc::clone(&measured);
    bingux_ui::embed::warm_process_caches();
    let began = thread_cpu();
    let mut root = EmbedRoot::new(
        move || {
            let report = Rc::clone(&report);
            desktop_scope(
                desk_dialog(intro::TITLE, intro::BODY)
                    .width(intro::WIDTH)
                    .rows(intro::ENTRIES)
                    .secondary(intro::SETTINGS, |()| {})
                    .primary(intro::DISMISS, |()| {})
                    .on_size(move |size: (f32, f32)| report.set(size)),
            )
        },
        (intro::WIDTH, 600.0),
        1.0,
        Appearance::default(),
    );
    root.set_paint_check(false);
    let mut pixels = vec![0; root.pixel_buffer_len()];
    let mut costs = Costs::default();
    eprintln!(
        "PAINTCOST card new: {} us of the thread's CPU",
        (thread_cpu() - began).as_micros()
    );
    // The first turns one by one: what a plugin pays when the card opens, once the fonts are warm.
    for turn in 0..6 {
        let ticking = thread_cpu();
        root.tick(Instant::now());
        let ticked = thread_cpu();
        let shown = !root.render(&mut pixels).is_empty();
        let painted = thread_cpu();
        eprintln!(
            "PAINTCOST card turn {turn}: tick {} us, render {} us, picture {shown}",
            (ticked - ticking).as_micros(),
            (painted - ticked).as_micros()
        );
        std::thread::sleep(Duration::from_millis(16));
    }
    for _ in 0..30 {
        costs.frame(&mut root, &mut pixels);
        std::thread::sleep(Duration::from_millis(16));
    }
    let (width, height) = measured.get();
    assert!(width > 0.0 && height > 0.0, "the card says how large it is");
    root.resize((width, height));
    pixels.resize(root.pixel_buffer_len(), 0);
    for _ in 0..30 {
        costs.frame(&mut root, &mut pixels);
        std::thread::sleep(Duration::from_millis(16));
    }
    costs.report("card settle");
    for _round in 0..3 {
        let mut y = 20.0;
        while y < height {
            root.pointer_move(width / 2.0, y);
            for _ in 0..10 {
                costs.frame(&mut root, &mut pixels);
                std::thread::sleep(Duration::from_millis(20));
            }
            y += 40.0;
        }
    }
    costs.report("card hover");
    for _ in 0..12 {
        root.key(&KeyEvent::down("Tab", "\t"));
        root.key(&KeyEvent::up("Tab"));
        for _ in 0..12 {
            costs.frame(&mut root, &mut pixels);
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    costs.report("card focus");
}
