//! A host that measures text before its warm-up has handed the text engine over makes no engine itself.
//!
//! The plugin thread of a compositor serves every plugin, and the interface font is found by running `fc-list` and waiting for it
//! (seconds, on a loaded machine with a cold cache). The host warms the fonts on a thread of its own ([`expect_warm_up`]); a plugin
//! that measures text with no root yet ([`text_width_at`]) used to build the thread's text engine on the spot when the warm-up had
//! not finished, which is that wait on the plugin thread. It now gets no width until the engine is there: it touches no font, starts
//! no program and leaves the thread with no engine, and it takes the warm-up's engine at the hand-over.
//!
//! This is a test binary of its own because the warm-up is a flag of the whole process: another test's root, built in a thread
//! beside this one, would wait for it too. Keep it the only test in this file.

use bingux_ui::controls::path_label::text_width_at;
use bingux_ui::embed::{expect_warm_up, prepare_thread, warm_process_caches};
use bingux_ui::typography::{BODY, CAPTION};

#[test]
fn measuring_before_the_hand_over_builds_no_engine_and_after_it_takes_the_warm_ups() {
    expect_warm_up();

    for style in [BODY, CAPTION] {
        assert_eq!(
            text_width_at("The quick brown fox", style, 14.0),
            None,
            "no width while the warm-up is in flight: the interface font is not made"
        );
    }
    // `prepare_thread` answers true when this thread has its fonts, and false while the warm-up is in flight and it has none.
    assert!(
        !prepare_thread(),
        "measuring text while the warm-up was in flight built this thread's text engine"
    );
    // Empty text takes no room whatever the fonts.
    assert_eq!(text_width_at("", BODY, 14.0), Some(0.0));

    std::thread::spawn(warm_process_caches)
        .join()
        .expect("the warm-up thread ends");

    let after = text_width_at("The quick brown fox", BODY, 14.0)
        .expect("a width once the warm-up has handed the engine over");
    assert!(after > 0.0, "the text is measured with the interface font");
    assert!(
        prepare_thread(),
        "measuring after the hand-over gave this thread the engine the warm-up made"
    );
    assert_eq!(
        text_width_at("The quick brown fox", BODY, 14.0),
        Some(after),
        "the width is remembered"
    );
}
