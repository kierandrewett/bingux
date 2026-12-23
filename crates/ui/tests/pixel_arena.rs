//! The pixels of a picture rasterised on a worker are made by the thread that shows it.
//!
//! The thread a compositor runs every plugin on frees a picture when the tree drops it (a graph is a new picture every reading). A
//! buffer a worker thread allocated sits in that worker's malloc arena, and freeing it takes that arena's lock: the plugin thread
//! sleeps for as long as the thread that holds the lock is not running, which on a busy machine was tens of milliseconds in the
//! middle of a callback. So an icon or a graph is drawn into a buffer the showing thread made, and the worker only draws; the buffer
//! is then in the showing thread's own arena, and its free waits for no one.
//!
//! The check reads where glibc put each picture's pixels (the arena a chunk belongs to is in its header), so it only runs on glibc.
//! It is a test binary of its own because glibc gives a thread an arena of its own only while fewer than eight per processor exist,
//! after which threads share: a binary that has run many tests has threads that share the arena of the one that drew the picture.
//! Keep it the only test in this file.

#![cfg(all(target_os = "linux", target_env = "gnu"))]

use std::time::{Duration, Instant};

use bingux_ui::embed::{Appearance, EmbedRoot};
use bingux_ui::icons::{Icon, icon};
use bingux_ui::style::IconSize;
use freya::prelude::*;

const FRAME: Duration = Duration::from_millis(16);

/// A row of large icons, each a picture rasterised on a worker.
#[derive(PartialEq, Clone)]
struct Icons;

impl Component for Icons {
    fn render(&self) -> impl IntoElement {
        let mut row = rect().horizontal();
        for name in [
            Icon::GoPrevious,
            Icon::GoNext,
            Icon::Computer,
            Icon::PreferencesSystem,
            Icon::EmblemSystem,
        ] {
            row = row.child(icon(name, IconSize::Hero, Color::BLACK));
        }
        row
    }
}

/// Which malloc arena holds the chunk `address` is in: `None` for a chunk of its own (mmapped, no arena), else the arena's address
/// (0 for the main arena).
fn arena_of(address: usize) -> Option<usize> {
    const IS_MMAPPED: usize = 0x2;
    const NON_MAIN_ARENA: usize = 0x4;
    // glibc's `HEAP_MAX_SIZE`: a heap of a thread's arena starts at a multiple of it, with the arena's address in its first word.
    const HEAP_MAX_SIZE: usize = 64 << 20;
    // SAFETY: `address` is the start of a chunk glibc returned, so the word before it is the chunk's size and flags, and a chunk
    // flagged as a non-main arena's lies in a heap that starts with its `heap_info`.
    unsafe {
        let size = *((address - std::mem::size_of::<usize>()) as *const usize);
        if size & IS_MMAPPED != 0 {
            None
        } else if size & NON_MAIN_ARENA != 0 {
            Some(*((address & !(HEAP_MAX_SIZE - 1)) as *const usize))
        } else {
            Some(0)
        }
    }
}

#[test]
fn the_pixels_of_a_picture_rasterised_on_a_worker_are_in_the_arena_of_the_thread_that_shows_it() {
    let mut root = EmbedRoot::new(
        || Icons.into_element(),
        (320.0, 120.0),
        2.0,
        Appearance::default(),
    );
    // A chunk this thread made, as large as a picture: where this thread's allocations are.
    let probe = vec![0_u8; 96 * 96 * 4];
    let own = arena_of(probe.as_ptr() as usize);
    assert!(
        own.is_some(),
        "the probe is in an arena, not a chunk of its own"
    );

    let mut pixels = vec![0_u8; root.pixel_buffer_len()];
    // Ticks until the pictures have landed: the cache holds them (the icons that share a source share a picture) and the root says it
    // is whole, for three turns in a row.
    let end = Instant::now() + Duration::from_secs(60);
    let mut whole = 0;
    while whole < 3 && Instant::now() < end {
        root.tick(Instant::now());
        root.render(&mut pixels);
        whole = if root.is_whole() && root.picture_addresses().len() >= 4 {
            whole + 1
        } else {
            0
        };
        std::thread::sleep(FRAME);
    }
    assert!(whole >= 3, "every icon was rasterised");

    let addresses = root.picture_addresses();
    assert!(
        addresses.len() >= 4,
        "the cache holds the icons' pictures: {} pictures",
        addresses.len()
    );
    for address in addresses {
        assert_eq!(
            arena_of(address),
            own,
            "a picture's pixels are in another thread's arena (the worker that drew them): {address:#x}"
        );
    }
    drop(probe);
}
