//! Contract tests of the OSD plugin: its surface library against Gnoblin's test compositor.
//!
//! They assert what pixels cannot show: one tight node per output in the overlay band that takes no input, where it
//! sits, the compositor-side motion with its curve and duration, that a record names its outputs by connector, that an idle
//! card writes nothing, and that a card says what it shows to a screen reader. The compositor applies the real write rules, so
//! a write the schema refuses fails a test with its reason.
#[path = "../../../host/tests/support/mod.rs"]
mod support;

use std::time::Duration;

use bingux_shell_host::dock_edge::Edge;
use bingux_shell_host::{Insets, Nid};
use bingux_shell_osd::Osd;
use bingux_shell_osd::state::Targets;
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
    let osd = Osd::new();
    osd.install(&mut rig.shell);
    rig.start();
    rig.turn();
    osd
}

/// Shows `reading` on `targets` and takes turns, in real time, until the cards on `outputs` are up: each has played its entrance and
/// the shell has written its picture. A card waits for its icon, which a worker rasterises, before it fades in, so the turn that
/// shows it is not the turn that plays its entrance. A turn that has used its CPU slice leaves the next card's picture to the
/// following turn (`timing::SLICE`): on a quick machine the picture follows the entrance in the same turn, on a slower one a turn
/// later.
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
        let playing = nodes.iter().all(|node| {
            rig.comp.number(node.0, "opacity") == 1.0 || !timed(rig, *node, "opacity").is_empty()
        });
        if playing
            && nodes
                .iter()
                .all(|node| rig.stage().picture_writes(*node) >= 1)
        {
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

fn dock_at(top: f64) -> Edge {
    Edge {
        output: "DP-1".to_owned(),
        top,
        visible: true,
    }
}

#[test]
fn the_card_stands_16_over_the_default_dock_while_none_reports() {
    let mut rig = Rig::new(&two_outputs());
    setup(&mut rig);
    // The QML's `dockTopFromBottom + dockPadding + gap * 2` with the default dock: 88 + 8 + 8 + 16.
    for name in ["bingux-osd DP-1", "bingux-osd HDMI-A-1"] {
        let node = rig.node(name);
        let height = rig.comp.number(node.0, "height");
        let bottom = if name.ends_with("DP-1") {
            1080.0
        } else {
            720.0
        };
        assert_eq!(
            rig.comp.number(node.0, "y"),
            bottom - height - 120.0,
            "{name}"
        );
    }
}

#[test]
fn the_dock_edge_moves_the_card_with_the_dock_and_back_when_the_dock_goes() {
    let mut rig = Rig::new(&two_outputs());
    let osd = setup(&mut rig);
    let node = rig.node("bingux-osd DP-1");
    let height = rig.comp.number(node.0, "height");
    // An icon of 80: the dock's surface is 112 high and 8 off the edge, so the card is 120 + 8 + 16 up.
    osd.follow_dock(&dock_at(120.0));
    rig.turn();
    assert_eq!(rig.comp.number(node.0, "y"), 1080.0 - height - 144.0);
    // An icon of 32: the card keeps 72 + 8 + 16 over the output's edge, under the room of the default dock.
    osd.follow_dock(&dock_at(72.0));
    rig.turn();
    assert_eq!(rig.comp.number(node.0, "y"), 1080.0 - height - 96.0);
    // No dock reports: the QML with `desktop.dock` off, where `dockTopFromBottom` is still the settled dock's 96 (`Dock.qml:446`) and
    // the card stands 96 + 8 + 16 up (`shell.qml:334`).
    osd.follow_dock(&Edge::absent());
    rig.turn();
    assert_eq!(rig.comp.number(node.0, "y"), 1080.0 - height - 120.0);
    assert_eq!(rig.warnings(), Vec::<String>::new());
}

/// The sidebar covers a side of the output: the host centres the card in what it leaves (`OsdSurface.qml:22-25`), and puts it back
/// when the sidebar goes. The plugin's callback for `inset::follow` is empty because the host moves the node.
#[test]
fn a_covered_side_moves_the_card_into_the_room_that_is_left() {
    let mut rig = Rig::new(&two_outputs());
    setup(&mut rig);
    let node = rig.node("bingux-osd DP-1");
    let other = rig.node("bingux-osd HDMI-A-1");
    let (x, y) = (rig.comp.number(node.0, "x"), rig.comp.number(node.0, "y"));
    assert_eq!(x, 780.0);
    let handle = rig.shell.handle();
    handle.set_output_insets(
        "DP-1",
        Insets {
            left: 400,
            ..Insets::default()
        },
    );
    rig.turn();
    // The room is 400..1920 wide: 1520, so the 360 px card stands at 400 + 580.
    assert_eq!(rig.comp.number(node.0, "x"), 980.0);
    assert_eq!(
        rig.comp.number(node.0, "y"),
        y,
        "only the covered side moves it"
    );
    assert_eq!(
        rig.comp.number(other.0, "x"),
        1920.0 + 460.0,
        "the other output keeps its place"
    );
    handle.set_output_insets("DP-1", Insets::default());
    rig.turn();
    assert_eq!(rig.comp.number(node.0, "x"), x, "the card goes back");
    assert_eq!(rig.warnings(), Vec::<String>::new());
}

#[test]
fn a_dock_edge_known_before_the_card_is_installed_places_it_there() {
    let mut rig = Rig::new(&two_outputs());
    let osd = Osd::new();
    osd.follow_dock(&dock_at(120.0));
    osd.install(&mut rig.shell);
    rig.start();
    rig.turn();
    let node = rig.node("bingux-osd DP-1");
    let height = rig.comp.number(node.0, "height");
    assert_eq!(rig.comp.number(node.0, "y"), 1080.0 - height - 144.0);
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
    // The card is on show for 1.5 s from the moment it can be seen, which is some real time after it was asked for (its icon is
    // rasterised on a worker), and how long that takes depends on the machine. So the test does not count on a quiet one: it
    // notes when the card was asked for, lets the clock run in small steps until the fade-out is written, and checks the time that
    // passed. The fade cannot start before 1.5 s after the request, and it is the one fade-out of the card. The cards of both
    // outputs are waited for first: an icon rasterised late on the second output restarts the shared record's clock.
    let asked = rig.now;
    show_and_wait(
        &mut rig,
        &osd,
        Targets::All,
        volume(0.63),
        &["DP-1", "HDMI-A-1"],
    );
    let node = rig.node("bingux-osd DP-1");
    let step = Duration::from_millis(20);
    let entrance_scales = timed(&rig, node, "scale").len();
    let fade = loop {
        let fades: Vec<_> = timed(&rig, node, "opacity")
            .into_iter()
            .filter(|(to, ..)| to == &vec![0.0])
            .collect();
        if !fades.is_empty() {
            break fades;
        }
        assert!(
            rig.now.duration_since(asked) < Duration::from_secs(10),
            "the card never faded out"
        );
        rig.advance(step);
    };
    let seen = rig.now.duration_since(asked);
    assert!(
        seen >= Duration::from_millis(1500),
        "the fade-out was written {seen:?} after the card was asked for, before its 1.5 s"
    );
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
    assert_eq!(
        timed(&rig, node, "scale").len(),
        entrance_scales,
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

/// Takes turns until the card `node` is `width` wide, for at most ten seconds of real time, and answers the width it has.
fn width_settles_at(rig: &mut Rig, node: Nid, width: f64) -> f64 {
    rig.until(Duration::from_secs(10), |rig| {
        rig.comp.number(node.0, "width") == width
    });
    rig.comp.number(node.0, "width")
}

/// The width is each output's own: a narrow output's card is cut to what that output leaves, a mode change re-fits it with no new
/// card, and a removed output narrows nothing (`OsdSurface.qml:22-25`: `availableWidth` is read per output window).
#[test]
fn the_card_width_is_each_outputs_own_and_follows_its_mode() {
    let mut rig = Rig::new(&[
        (ONE, "DP-1", (0.0, 0.0, 1920.0, 1080.0), 1.0),
        (TWO, "HDMI-A-1", (1920.0, 0.0, 300.0, 600.0), 1.0),
    ]);
    let osd = setup(&mut rig);
    let wide = rig.node("bingux-osd DP-1");
    let narrow = rig.node("bingux-osd HDMI-A-1");
    assert_eq!(rig.comp.number(wide.0, "width"), 360.0);
    assert_eq!(
        width_settles_at(&mut rig, narrow, 268.0),
        268.0,
        "the narrow output cuts only its own card"
    );
    // The narrow output widens: its card follows, with no new card.
    rig.comp
        .external_set(TWO, "width", MirrorValue::Double(1280.0));
    assert_eq!(
        width_settles_at(&mut rig, narrow, 360.0),
        360.0,
        "a mode change re-fits"
    );
    // The output narrows again: the other output's card is as it was.
    rig.comp
        .external_set(TWO, "width", MirrorValue::Double(300.0));
    assert_eq!(width_settles_at(&mut rig, narrow, 268.0), 268.0);
    assert_eq!(rig.comp.number(wide.0, "width"), 360.0);
    // It goes: nothing remembers it.
    rig.comp.destroy(TWO);
    rig.turn();
    osd.show(0, Targets::All, volume(0.6), rig.now);
    assert_eq!(width_settles_at(&mut rig, wide, 360.0), 360.0);
}

/// `OsdSurface.qml:22-25`: a sidebar on an output covers part of it, and the card there is centred in what it leaves and no wider
/// than that less a padding unit at each side; another output's card does not move. Contract of `set_output_insets`, which the
/// sidebar sets and clears.
#[test]
fn an_output_inset_moves_and_narrows_the_card_on_that_output_only() {
    let mut rig = Rig::new(&two_outputs());
    let osd = setup(&mut rig);
    osd.show(0, Targets::All, volume(0.5), rig.now);
    let (first, second) = (rig.node("bingux-osd DP-1"), rig.node("bingux-osd HDMI-A-1"));
    width_settles_at(&mut rig, first, 360.0);
    let rect = |rig: &Rig, node: Nid| {
        (
            rig.comp.number(node.0, "x"),
            rig.comp.number(node.0, "width"),
        )
    };
    assert_eq!(rect(&rig, first), (780.0, 360.0));
    let before = rect(&rig, second);

    // A sidebar of 576 on the right: the card is centred in the 1344 that are left.
    rig.shell.handle().set_output_insets(
        "DP-1",
        Insets {
            right: 576,
            ..Insets::default()
        },
    );
    rig.turn();
    assert_eq!(rect(&rig, first), (492.0, 360.0));
    assert_eq!(rect(&rig, second), before, "another output is not covered");

    // On the left it moves the other way.
    rig.shell.handle().set_output_insets(
        "DP-1",
        Insets {
            left: 300,
            ..Insets::default()
        },
    );
    rig.turn();
    assert_eq!(rect(&rig, first), (300.0 + (1620.0 - 360.0) / 2.0, 360.0));

    // A sidebar that leaves 320: the card is 288 wide in what is left.
    rig.shell.handle().set_output_insets(
        "DP-1",
        Insets {
            right: 1600,
            ..Insets::default()
        },
    );
    rig.turn();
    assert_eq!(rect(&rig, first), (16.0, 288.0));

    // It goes: the card is centred on the output again.
    rig.shell
        .handle()
        .set_output_insets("DP-1", Insets::default());
    rig.turn();
    assert_eq!(rect(&rig, first), (780.0, 360.0));
    assert_eq!(rig.warnings(), Vec::<String>::new());
}
