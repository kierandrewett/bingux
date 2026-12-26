//! Contract tests of the OSD plugin: its surface library against Gnoblin's test compositor.
//!
//! They assert what pixels cannot show: one tight node per output in the overlay band that takes no input, where it
//! sits, the compositor-side motion with its curve and duration, that a record names its outputs by connector, that an idle
//! card writes nothing, and that a card says what it shows to a screen reader. The compositor applies the real write rules, so
//! a write the schema refuses fails a test with its reason.
#[path = "../../../host/tests/support/mod.rs"]
mod support;

use std::time::Duration;

use bingux_shell_host::Nid;
use bingux_shell_osd::state::Targets;
use bingux_shell_osd::{Config, Osd};
use bingux_ui::desktop::OsdReading;
use gnoblin_tree_client::tree_mirror::{MirrorValue, TxOp};
use support::{Rig, SOFTWARE_KINDS};

const ONE: u64 = 30;
const TWO: u64 = 31;

fn volume(level: f64) -> OsdReading {
    OsdReading::new("audio-volume-medium-symbolic", "Speakers", level, 1.0)
}

type Output = (u64, &'static str, (f64, f64, f64, f64), f64);

fn two_outputs() -> [Output; 2] {
    [
        (ONE, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0),
        (TWO, "HDMI-A-1", (1920.0, 0.0, 1280.0, 720.0), 2.0),
    ]
}

fn setup(rig: &mut Rig) -> Osd {
    let osd = Osd::new(Config::default());
    osd.install(&mut rig.shell);
    rig.start();
    rig.turn();
    osd
}

/// Shows `reading` on `targets` and takes turns, in real time, until the cards on `outputs` are up. A card waits for its icon, which a
/// worker rasterises, before it fades in, so the turn that shows it is not the turn that plays its entrance.
fn show_and_wait(
    rig: &mut Rig,
    osd: &Osd,
    targets: Targets,
    reading: OsdReading,
    outputs: &[&str],
) {
    osd.show(0, targets, reading, rig.now);
    let nodes: Vec<Nid> = outputs
        .iter()
        .map(|name| rig.node(&format!("bingux-osd {name}")))
        .collect();
    let end = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        rig.turn();
        if nodes.iter().all(|node| {
            rig.comp.number(node.0, "opacity") == 1.0 || !timed(rig, *node, "opacity").is_empty()
        }) {
            return;
        }
        assert!(
            std::time::Instant::now() < end,
            "the cards on {outputs:?} never came up"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// The timed writes of one property of a node, as (value, seconds, samples).
fn timed(rig: &Rig, node: Nid, key: &str) -> Vec<(Vec<f64>, f64, Vec<f64>)> {
    rig.comp
        .ops()
        .into_iter()
        .filter_map(|op| match op {
            TxOp::Set {
                node: n,
                key: k,
                value,
                seconds: Some(seconds),
                samples,
                ..
            } if n == node.0 && k == key => {
                let to = match value {
                    MirrorValue::Double(to) => vec![to],
                    MirrorValue::List(list) => list,
                    other => panic!("{other:?}"),
                };
                Some((to, seconds, samples.unwrap_or_default()))
            }
            _ => None,
        })
        .collect()
}

fn near(samples: &[f64], at: f64) -> f64 {
    samples[((samples.len() - 1) as f64 * at).round() as usize]
}

fn out_cubic(t: f64) -> f64 {
    1.0 - (1.0 - t).powi(3)
}

fn text(rig: &Rig, node: Nid, key: &str) -> Option<MirrorValue> {
    rig.comp.value(node.0, key)
}

#[test]
fn each_output_has_a_tight_overlay_node_that_takes_no_input() {
    let mut rig = Rig::new(&two_outputs());
    setup(&mut rig);
    for (name, width, height) in [("DP-1", 1920.0, 1080.0), ("HDMI-A-1", 1280.0, 720.0)] {
        let node = rig.node(&format!("bingux-osd {name}"));
        assert_eq!(
            text(&rig, node, "band"),
            Some(MirrorValue::Text("overlay".to_owned()))
        );
        assert_eq!(
            text(&rig, node, "input"),
            Some(MirrorValue::Bool(false)),
            "a click goes through the card"
        );
        assert_eq!(rig.comp.number(node.0, "width"), 360.0);
        assert_eq!(rig.comp.number(node.0, "height"), 100.0);
        // Centred, 104 px of dock and 16 px of gap up from the bottom edge.
        let x = if name == "DP-1" { 0.0 } else { 1920.0 };
        assert_eq!(
            rig.comp.number(node.0, "x"),
            x + ((width - 360.0) / 2.0_f64).floor()
        );
        assert_eq!(rig.comp.number(node.0, "y"), height - 100.0 - 120.0);
        assert_eq!(
            rig.comp.number(node.0, "opacity"),
            0.0,
            "nothing to show yet"
        );
    }
    assert_eq!(
        rig.stage().reserved(ONE),
        [0; 4],
        "the card reserves no room"
    );
    assert_eq!(rig.warnings(), Vec::<String>::new());
}

#[test]
fn the_dock_clearance_moves_the_card() {
    let mut rig = Rig::new(&two_outputs());
    let osd = Osd::new(Config { dock_clearance: 80 });
    osd.install(&mut rig.shell);
    rig.start();
    rig.turn();
    let node = rig.node("bingux-osd DP-1");
    assert_eq!(rig.comp.number(node.0, "y"), 1080.0 - 100.0 - 96.0);
}

#[test]
fn an_idle_card_writes_nothing() {
    let mut rig = Rig::new(&two_outputs());
    setup(&mut rig);
    rig.comp.clear_sent();
    for _ in 0..5 {
        rig.advance(Duration::from_millis(500));
    }
    assert_eq!(
        rig.stage().any_picture_writes(),
        0,
        "an idle card paints nothing"
    );
    assert!(
        rig.comp.ops().is_empty(),
        "and sends nothing: {:?}",
        rig.comp.ops()
    );
}

#[test]
fn a_record_fades_and_scales_in_over_160_ms_along_out_cubic() {
    let mut rig = Rig::new(&two_outputs());
    let osd = setup(&mut rig);
    rig.comp.clear_sent();
    show_and_wait(
        &mut rig,
        &osd,
        Targets::All,
        volume(0.63),
        &["DP-1", "HDMI-A-1"],
    );
    for name in ["DP-1", "HDMI-A-1"] {
        let node = rig.node(&format!("bingux-osd {name}"));
        let fade = timed(&rig, node, "opacity");
        assert_eq!(fade.len(), 1, "{name}: {fade:?}");
        assert_eq!((fade[0].0.clone(), fade[0].1), (vec![1.0], 0.16));
        let zoom = timed(&rig, node, "scale");
        assert_eq!(zoom.len(), 1, "{name}: {zoom:?}");
        assert_eq!((zoom[0].0.clone(), zoom[0].1), (vec![1.0, 1.0, 1.0], 0.16));
        for samples in [&fade[0].2, &zoom[0].2] {
            assert_eq!(samples.first(), Some(&0.0));
            assert_eq!(samples.last(), Some(&1.0));
            assert!(
                (near(samples, 0.5) - out_cubic(0.5)).abs() < 0.03,
                "{samples:?}"
            );
        }
        // The scale starts at 0.9 and the opacity at 0, both written at once.
        let starts: Vec<MirrorValue> = rig
            .comp
            .ops()
            .into_iter()
            .filter_map(|op| match op {
                TxOp::Set {
                    node: n,
                    key,
                    value,
                    seconds: None,
                    ..
                } if n == node.0 && (key == "opacity" || key == "scale") => Some(value),
                _ => None,
            })
            .collect();
        assert!(
            starts.contains(&MirrorValue::Double(0.0))
                && starts.iter().any(|start| matches!(start, MirrorValue::List(list)
                    if list.len() == 3 && list[..2].iter().all(|scale| (scale - 0.9).abs() < 1e-6))),
            "{name}: starts clear and at 0.9: {starts:?}"
        );
        assert!(rig.stage().picture_writes(node) >= 1, "the card is painted");
    }
    assert_eq!(rig.warnings(), Vec::<String>::new());
}

#[test]
fn a_card_says_what_it_shows() {
    let mut rig = Rig::new(&two_outputs());
    let osd = setup(&mut rig);
    show_and_wait(&mut rig, &osd, Targets::All, volume(0.63), &["DP-1"]);
    let node = rig.node("bingux-osd DP-1");
    assert_eq!(
        text(&rig, node, "label"),
        Some(MirrorValue::Text("Volume 63%".to_owned()))
    );
}

#[test]
fn a_record_expires_after_a_second_and_a_half_and_fades_out_over_180_ms() {
    let mut rig = Rig::new(&two_outputs());
    let osd = setup(&mut rig);
    show_and_wait(
        &mut rig,
        &osd,
        Targets::All,
        volume(0.63),
        &["DP-1", "HDMI-A-1"],
    );
    rig.advance(Duration::from_millis(1400));
    let node = rig.node("bingux-osd DP-1");
    rig.comp.clear_sent();
    rig.advance(Duration::from_millis(100));
    let fade = timed(&rig, node, "opacity");
    assert_eq!(fade.len(), 1, "{fade:?}");
    assert_eq!((fade[0].0.clone(), fade[0].1), (vec![0.0], 0.18));
    let samples = &fade[0].2;
    for (index, sample) in samples.iter().enumerate() {
        let t = index as f64 / (samples.len() - 1) as f64;
        assert!(
            (sample - out_cubic(t)).abs() < 0.01,
            "sample {index} of {samples:?}"
        );
    }
    assert!(
        timed(&rig, node, "scale").is_empty(),
        "the exit does not scale"
    );
}

#[test]
fn a_newer_record_restarts_the_clock_and_plays_no_entrance() {
    let mut rig = Rig::new(&two_outputs());
    let osd = setup(&mut rig);
    show_and_wait(
        &mut rig,
        &osd,
        Targets::All,
        volume(0.2),
        &["DP-1", "HDMI-A-1"],
    );
    rig.advance(Duration::from_millis(1000));
    let node = rig.node("bingux-osd DP-1");
    rig.comp.clear_sent();
    osd.show(0, Targets::All, volume(0.4), rig.now);
    rig.turn();
    assert!(timed(&rig, node, "opacity").is_empty(), "no new fade");
    assert!(timed(&rig, node, "scale").is_empty(), "no new entrance");
    // 1.0 s after the first and 1.0 s after the second: the first would have gone by now.
    rig.advance(Duration::from_millis(1000));
    assert!(timed(&rig, node, "opacity").is_empty(), "still on show");
    rig.advance(Duration::from_millis(600));
    assert_eq!(timed(&rig, node, "opacity").len(), 1, "fading out now");
}

#[test]
fn a_record_during_the_fade_brings_the_card_back_without_an_entrance() {
    let mut rig = Rig::new(&two_outputs());
    let osd = setup(&mut rig);
    show_and_wait(
        &mut rig,
        &osd,
        Targets::All,
        volume(0.2),
        &["DP-1", "HDMI-A-1"],
    );
    rig.advance(Duration::from_millis(1500));
    let node = rig.node("bingux-osd DP-1");
    rig.comp.clear_sent();
    rig.advance(Duration::from_millis(60));
    osd.show(0, Targets::All, volume(0.5), rig.now);
    rig.turn();
    let fade = timed(&rig, node, "opacity");
    assert_eq!(fade.len(), 1, "{fade:?}");
    assert_eq!((fade[0].0.clone(), fade[0].1), (vec![1.0], 0.16));
    assert!(timed(&rig, node, "scale").is_empty());
}

#[test]
fn a_record_names_its_outputs_by_connector() {
    let mut rig = Rig::new(&two_outputs());
    let osd = setup(&mut rig);
    rig.comp.clear_sent();
    show_and_wait(
        &mut rig,
        &osd,
        Targets::Named(vec!["HDMI-A-1".to_owned()]),
        volume(0.5),
        &["HDMI-A-1"],
    );
    let named = rig.node("bingux-osd HDMI-A-1");
    let other = rig.node("bingux-osd DP-1");
    assert_eq!(timed(&rig, named, "opacity").len(), 1);
    assert!(
        timed(&rig, other, "opacity").is_empty(),
        "the other output shows nothing"
    );
    assert_eq!(rig.stage().picture_writes(other), 0);
}

#[test]
fn reduced_motion_plays_everything_at_once_on_the_software_renderer() {
    let mut rig = Rig::with_kinds(&two_outputs(), &SOFTWARE_KINDS);
    let osd = setup(&mut rig);
    rig.comp.clear_sent();
    show_and_wait(&mut rig, &osd, Targets::All, volume(0.63), &["DP-1"]);
    let node = rig.node("bingux-osd DP-1");
    let fade = timed(&rig, node, "opacity");
    assert!(
        fade.iter().all(|(_, seconds, _)| *seconds == 0.0),
        "no motion without programs: {fade:?}"
    );
    assert_eq!(rig.comp.number(node.0, "opacity"), 1.0);
}

#[test]
fn a_status_card_is_a_card_with_no_level() {
    let mut rig = Rig::new(&two_outputs());
    let osd = setup(&mut rig);
    show_and_wait(
        &mut rig,
        &osd,
        Targets::All,
        OsdReading::status("display-brightness-symbolic", ""),
        &["DP-1"],
    );
    let node = rig.node("bingux-osd DP-1");
    assert_eq!(
        text(&rig, node, "label"),
        Some(MirrorValue::Text("Brightness".to_owned()))
    );
}

/// `OsdCard.qml:66-67`: the card is 100 px tall with a bar, 80 without, and the icon alone is 80 square. The surface takes the
/// size of the card on show.
#[test]
fn the_surface_takes_the_size_of_the_card_on_show() {
    let mut rig = Rig::new(&two_outputs());
    let osd = setup(&mut rig);
    let node = rig.node("bingux-osd DP-1");
    let size = |rig: &Rig| {
        (
            rig.comp.number(node.0, "width"),
            rig.comp.number(node.0, "height"),
        )
    };
    assert_eq!(size(&rig), (360.0, 100.0));
    for (reading, wanted) in [
        (
            OsdReading::status("display-brightness-symbolic", ""),
            (360.0, 80.0),
        ),
        (
            OsdReading::status("action-unavailable-symbolic", ""),
            (80.0, 80.0),
        ),
        (volume(0.5), (360.0, 100.0)),
    ] {
        osd.show(0, Targets::All, reading, rig.now);
        for _ in 0..20 {
            rig.turn();
        }
        assert_eq!(size(&rig), wanted);
    }
}

/// An output narrower than 392 px leaves less than 360 px: the card is as wide as the output less a padding unit at each side.
#[test]
fn a_narrow_output_shrinks_the_card() {
    let mut rig = Rig::new(&[(ONE, "DP-1", (0.0, 0.0, 300.0, 600.0), 1.0)]);
    let osd = setup(&mut rig);
    osd.show(0, Targets::All, volume(0.5), rig.now);
    for _ in 0..20 {
        rig.turn();
    }
    let node = rig.node("bingux-osd DP-1");
    assert_eq!(rig.comp.number(node.0, "width"), 268.0);
}

/// A removed output no longer narrows the card, and a card on show follows an output that changes its mode: the width is the
/// narrowest of the outputs there are now, not of every output the plugin ever saw.
#[test]
fn the_card_width_follows_the_outputs_there_are() {
    let mut rig = Rig::new(&[
        (ONE, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0),
        (TWO, "", (1920.0, 0.0, 300.0, 600.0), 1.0),
    ]);
    let osd = setup(&mut rig);
    osd.show(0, Targets::All, volume(0.5), rig.now);
    for _ in 0..20 {
        rig.turn();
    }
    let wide = rig.node("bingux-osd DP-1");
    assert_eq!(
        rig.comp.number(wide.0, "width"),
        268.0,
        "the narrow output (which names no connector) sets the width"
    );
    // The narrow output widens: the card on show follows, with no new card.
    rig.comp
        .external_set(TWO, "width", MirrorValue::Double(1280.0));
    for _ in 0..20 {
        rig.turn();
    }
    assert_eq!(
        rig.comp.number(wide.0, "width"),
        360.0,
        "a mode change re-fits"
    );
    // The output narrows again and then goes: nothing remembers it.
    rig.comp
        .external_set(TWO, "width", MirrorValue::Double(300.0));
    for _ in 0..20 {
        rig.turn();
    }
    assert_eq!(rig.comp.number(wide.0, "width"), 268.0);
    rig.comp.destroy(TWO);
    for _ in 0..20 {
        rig.turn();
    }
    osd.show(0, Targets::All, volume(0.6), rig.now);
    for _ in 0..20 {
        rig.turn();
    }
    assert_eq!(
        rig.comp.number(wide.0, "width"),
        360.0,
        "the removed output no longer narrows the card"
    );
}
