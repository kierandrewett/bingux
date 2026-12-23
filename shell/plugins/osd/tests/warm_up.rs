//! A card asked for while the process's text engine is still being made is on show for its whole time once the engine is there.
//!
//! The OSD's card is a root like any other: while the host's font warm-up makes the text engine (reading the interface font from a
//! cold disk on a busy machine takes seconds) the root has built nothing and cannot draw. A record that aged in the meantime would
//! have expired before its card was ever seen, so the record's 1.5 s count from the moment the card can be drawn, and the card
//! appears whenever it can.
//!
//! This is a test binary of its own because the warm-up is a flag of the whole process: a root of another test would wait too. Keep
//! it the only test in this file.
#[path = "../../../host/tests/support/mod.rs"]
mod support;

use std::time::Duration;

use bingux_shell_host::Nid;
use bingux_shell_osd::state::Targets;
use bingux_shell_osd::{Config, Osd};
use bingux_ui::desktop::OsdReading;
use bingux_ui::embed::{expect_warm_up, warm_process_caches};
use gnoblin_tree_client::tree_mirror::{MirrorValue, TxOp};
use support::Rig;

const OUTPUT: u64 = 30;

/// Whether the card has been given a timed write of its opacity since the last time the sent writes were cleared.
fn fading(rig: &Rig, node: Nid) -> Vec<f64> {
    rig.comp
        .ops()
        .into_iter()
        .filter_map(|op| match op {
            TxOp::Set {
                node: n,
                key,
                seconds: Some(_),
                value,
                ..
            } if n == node.0 && key == "opacity" => match value {
                MirrorValue::Double(to) => Some(to),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

#[test]
fn a_card_asked_for_before_the_engine_exists_is_shown_for_its_whole_time_once_it_does() {
    expect_warm_up();
    let mut rig = Rig::new(&[(OUTPUT, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0)]);
    let osd = Osd::new(Config::default());
    osd.install(&mut rig.shell);
    rig.start();
    rig.turn();
    let node = rig.node("bingux-osd DP-1");
    osd.show(
        0,
        Targets::All,
        OsdReading::new("audio-volume-medium-symbolic", "Speakers", 0.63, 1.0),
        rig.now,
    );

    // Ten seconds go by with the root waiting for its fonts: nothing is drawn, and nothing is on the way.
    for _ in 0..10 {
        rig.advance(Duration::from_secs(1));
    }
    assert_eq!(
        rig.comp.number(node.0, "opacity"),
        0.0,
        "the card has not been drawn"
    );
    assert!(fading(&rig, node).is_empty(), "and no motion has started");

    // The engine is made; the card comes up, in real time as its icon is rasterised on a worker.
    std::thread::spawn(warm_process_caches)
        .join()
        .expect("the warm-up ends");
    let end = std::time::Instant::now() + Duration::from_secs(10);
    while rig.comp.number(node.0, "opacity") != 1.0 && fading(&rig, node).is_empty() {
        rig.turn();
        assert!(
            std::time::Instant::now() < end,
            "the card never came up after the engine was made"
        );
        std::thread::sleep(Duration::from_millis(2));
    }

    // It has its whole time from here, not what was left of the record's time when it was asked for.
    rig.comp.clear_sent();
    rig.advance(Duration::from_millis(1400));
    assert!(
        fading(&rig, node).is_empty(),
        "the card is still on show after 1.4 s"
    );
    rig.advance(Duration::from_millis(100));
    assert_eq!(
        fading(&rig, node),
        vec![0.0],
        "and fades out at 1.5 s from when it came up"
    );
}
