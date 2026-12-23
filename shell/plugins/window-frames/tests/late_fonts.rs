//! A bar made while the host's font warm-up runs gets its height when the warm-up ends.
//!
//! A root mounted while the host warms the fonts builds nothing until the text engine is handed over (`expect_warm_up`). The bar reads
//! how much room it takes above the window from the layout of that root, so a bar made in the first moments of the plugin has no
//! height at first. It used to keep none for good: the frame sat over the top of the window's content and the window got no room
//! for it. Now the bar reads the height when the root has built and tells its sink, which places the frame again.
//!
//! This is a test binary of its own because the warm-up is a flag of the whole process: another test's root, built in a thread beside
//! this one, would wait for it too. Keep it the only test in this file.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use bingux_shell_host::{Caps, Input};
use bingux_shell_window_frames::bar::{Bar, Sink};
use bingux_ui::embed::{Appearance, WindowRequest, expect_warm_up, warm_process_caches};
use bingux_ui::style::{Dim, SizeClass};

/// A sink that counts how often the bar said it had its height.
#[derive(Default)]
struct Counting {
    laid_out: Cell<u32>,
}

impl Sink for Counting {
    fn input(&self, _: &Input) {}

    fn request(&self, _: WindowRequest) {}

    fn laid_out(&self) {
        self.laid_out.set(self.laid_out.get() + 1);
    }
}

#[test]
fn a_bar_made_while_the_fonts_warm_has_no_height_until_the_root_builds_and_then_tells_its_sink() {
    expect_warm_up();
    let sink = Rc::new(Counting::default());
    let (bar, mut content) = Bar::new(
        "Terminal",
        500.0,
        sink.clone(),
        Caps::default(),
        Appearance::default(),
    );
    assert_eq!(
        bar.chrome(),
        0.0,
        "the root waits for the warm-up, so it has not been laid out"
    );
    content.tick(Instant::now());
    assert_eq!(
        bar.chrome(),
        0.0,
        "a turn of the host in the meantime builds nothing"
    );
    assert_eq!(sink.laid_out.get(), 0);

    std::thread::spawn(warm_process_caches)
        .join()
        .expect("the warm-up thread ends");

    let deadline = Instant::now() + Duration::from_secs(10);
    while bar.chrome() == 0.0 && Instant::now() < deadline {
        content.tick(Instant::now());
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(
        bar.chrome(),
        Dim::TitleBar.px_in(SizeClass::Regular) + Dim::Hairline.px_in(SizeClass::Regular),
        "the header and its hairline, as the root laid them out once it had its fonts"
    );
    assert_eq!(
        sink.laid_out.get(),
        1,
        "the sink hears of it once, so the frame is placed again"
    );
    content.tick(Instant::now());
    assert_eq!(
        sink.laid_out.get(),
        1,
        "and not again on the turns that follow"
    );
}
