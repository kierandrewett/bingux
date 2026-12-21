//! Making and dropping embed roots does not grow the process.
//!
//! This is a test binary of its own because it measures the whole process's resident memory: any
//! other test running in a thread beside it (the unit tests run in parallel, in one process)
//! allocates and frees on its own schedule and moves the figure for reasons that are not a leak.
//! Keep it the only test in this file.

use std::time::{Duration, Instant};

use bingux_ui::embed::{Appearance, EmbedRoot};
use bingux_ui::group::Group;
use bingux_ui::rows::row;
use freya::prelude::*;

const FRAME: Duration = Duration::from_millis(16);

/// Rows with a hover.
#[derive(PartialEq, Clone)]
struct Rows;

impl Component for Rows {
    fn render(&self) -> impl IntoElement {
        Group::new(None::<String>).rows((0..4).map(|index| {
            row(format!("Row {index}"))
                .navigates()
                .on_press(|_| {})
                .into_element()
        }))
    }
}

/// Ticks and draws until three frames in a row have nothing to show, or 60 have passed.
fn settle(root: &mut EmbedRoot, pixels: &mut Vec<u8>) {
    pixels.resize(root.pixel_buffer_len(), 0);
    let mut quiet = 0;
    for _ in 0..60 {
        root.tick(Instant::now());
        if root.render(pixels).is_empty() {
            quiet += 1;
            if quiet == 3 {
                break;
            }
        } else {
            quiet = 0;
        }
        std::thread::sleep(FRAME);
    }
}

fn resident_kib() -> u64 {
    std::fs::read_to_string("/proc/self/statm")
        .ok()
        .and_then(|text| text.split_whitespace().nth(1)?.parse::<u64>().ok())
        .map_or(0, |pages| pages * 4)
}

#[test]
fn making_and_dropping_roots_does_not_grow_the_process() {
    let make = || {
        let mut root = EmbedRoot::new(
            || Rows.into_element(),
            (220.0, 310.0),
            1.0,
            Appearance::default(),
        );
        let mut pixels = Vec::new();
        settle(&mut root, &mut pixels);
    };
    for _ in 0..10 {
        make();
    }
    let before = resident_kib();
    for _ in 0..40 {
        make();
    }
    let grown = resident_kib().saturating_sub(before);
    eprintln!("resident growth over 40 roots: {grown} KiB");
    assert!(
        grown < 4096,
        "40 roots made and dropped left {grown} KiB behind"
    );
}
