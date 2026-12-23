//! A root mounted while the host's font warm-up is still running waits for its first stage: it makes no fonts itself, and draws when
//! the text engine is handed over, without waiting for the rest of the warm-up.
//!
//! The plugin thread of a compositor serves every plugin, and finding the interface font (`fc-list`, its file, fontconfig) takes
//! seconds with a cold cache on a busy machine, all of it waiting for a child process or the disk. The host announces its warm-up
//! thread ([`expect_warm_up`]) and a root mounted before the engine is made has built nothing, draws nothing and asks for no frame;
//! the hand-over of the engine wakes it, and its first frame is drawn then. What the warm-up does after that (the monospace family,
//! the fonts of other scripts) takes as long as the disk takes and nothing waits for it.
//!
//! This is a test binary of its own because the warm-up is a flag of the whole process: a root of another test, mounted in a thread
//! beside it, would wait too. Keep it the only test in this file.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use bingux_ui::embed::{
    Appearance, EmbedRoot, PointerButton, expect_warm_up, warm_process_caches_with,
};
use bingux_ui::group::Group;
use bingux_ui::rows::row;
use freya::prelude::*;

/// How many times a row was pressed.
#[derive(Clone)]
struct Pressed(Arc<AtomicUsize>);

impl PartialEq for Pressed {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

#[derive(PartialEq, Clone)]
struct Rows {
    pressed: Pressed,
}

impl Component for Rows {
    fn render(&self) -> impl IntoElement {
        let pressed = self.pressed.0.clone();
        Group::new(None::<String>).rows((0..2).map(|index| {
            let pressed = pressed.clone();
            row(format!("Row {index}"))
                .navigates()
                .on_press(move |_| {
                    pressed.fetch_add(1, Ordering::SeqCst);
                })
                .into_element()
        }))
    }
}

#[test]
fn a_root_mounted_during_the_warm_up_draws_when_the_engine_is_handed_over() {
    expect_warm_up();
    let pressed = Pressed(Arc::new(AtomicUsize::new(0)));
    let mut root = EmbedRoot::new(
        {
            let pressed = pressed.clone();
            move || Rows {
                pressed: pressed.clone(),
            }
        },
        (320.0, 120.0),
        1.0,
        Appearance::default(),
    );
    let woken = Arc::new(AtomicUsize::new(0));
    root.set_waker({
        let woken = Arc::clone(&woken);
        move || {
            woken.fetch_add(1, Ordering::SeqCst);
        }
    });
    let mut pixels = vec![0u8; root.pixel_buffer_len()];
    root.tick(Instant::now());
    assert!(
        root.render(&mut pixels).is_empty(),
        "the root draws nothing until the text engine exists"
    );
    assert!(
        pixels.iter().all(|byte| *byte == 0),
        "and leaves the buffer as it was"
    );
    assert_eq!(
        root.next_frame_due(),
        None,
        "it asks for no frame: the hand-over of the engine wakes it"
    );
    assert_eq!(woken.load(Ordering::SeqCst), 0, "nothing woke it yet");
    // A press while there is no tree to take it is kept, and reaches the row once the tree exists.
    root.pointer_move(60.0, 20.0);
    root.pointer_down(60.0, 20.0, PointerButton::Left);
    root.pointer_up(60.0, 20.0, PointerButton::Left);

    // The warm-up runs, and is held after the hand-over of the text engine for as long as the test takes to look at the root: what it
    // does after that is not what the root waits for.
    let (handed_over, handed) = mpsc::channel();
    let (release, released) = mpsc::channel::<()>();
    let warm = std::thread::spawn(move || {
        warm_process_caches_with(|part| {
            if part == "hand-over" {
                handed_over.send(()).expect("the test is listening");
                released.recv().expect("the test releases the warm-up");
            }
        });
    });
    handed
        .recv_timeout(Duration::from_secs(120))
        .expect("the warm-up hands the engine over");
    assert!(
        woken.load(Ordering::SeqCst) >= 1,
        "the hand-over of the engine woke the root's host"
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut drawn = false;
    while !drawn && Instant::now() < deadline {
        root.tick(Instant::now());
        drawn = !root.render(&mut pixels).is_empty();
        std::thread::sleep(Duration::from_millis(16));
    }
    assert!(
        !warm.is_finished(),
        "the warm-up thread is still in its second stage"
    );
    assert!(
        drawn,
        "the first frame is drawn once the engine is there, before the warm-up has ended"
    );
    assert!(
        pixels.iter().any(|byte| *byte != 0),
        "and it has the rows in it"
    );
    release.send(()).expect("the warm-up is waiting");
    warm.join().expect("the warm-up thread ends");
    for _ in 0..10 {
        root.tick(Instant::now());
        std::thread::sleep(Duration::from_millis(16));
    }
    assert!(
        pressed.0.load(Ordering::SeqCst) >= 1,
        "the press made before the root was drawn reached a row"
    );
}
