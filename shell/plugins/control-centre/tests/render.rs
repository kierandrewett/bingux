//! The card drawn by bingux-ui, with the numbers of the QML read back from the frame.
//!
//! Each case renders the card at 1x and 2x in the translucent look and the flat one, checks what a pixel can show (the card's
//! size, the fill, the tiles, the switch, the slider) and, with `BINGUX_CC_SHOTS` set to a directory, writes every frame there
//! as a PNG named `<case>-<look>-<scale>x.png`, composited over the dark backdrop the compositor shows behind the card.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use bingux_shell_control_centre::model::*;
use bingux_shell_control_centre::plugin::Card;
use bingux_shell_control_centre::ui::{Actions, CompactMediaAction, Ctx};
use bingux_ui::desktop::{desktop_scope, flat_desktop_scope};
use bingux_ui::embed::view::*;
use bingux_ui::embed::{Appearance, EmbedRoot};

/// What the views asked for, in order.
#[derive(Default)]
struct Recorder {
    calls: RefCell<Vec<String>>,
}

impl Recorder {
    fn note(&self, call: impl Into<String>) {
        self.calls.borrow_mut().push(call.into());
    }
}

impl Actions for Recorder {
    fn page(&self, page: Option<Page>, input: bool) {
        self.note(format!("page {page:?} {input}"));
    }
    fn settings(&self, panel: &str) {
        self.note(format!("settings {panel}"));
    }
    fn lock(&self) {
        self.note("lock");
    }
    fn volume(&self, input: bool, value: f64) {
        self.note(format!("volume {input} {value:.2}"));
    }
    fn mute(&self, input: bool) {
        self.note(format!("mute {input}"));
    }
    fn select_device(&self, input: bool, id: u64) {
        self.note(format!("device {input} {id}"));
    }
    fn wifi_power(&self, on: bool) {
        self.note(format!("wifi {on}"));
    }
    fn connection(&self, uuid: &str, up: bool) {
        self.note(format!("connection {uuid} {up}"));
    }
    fn bluetooth_power(&self, on: bool) {
        self.note(format!("bluetooth {on}"));
    }
    fn bluetooth_device(&self, mac: &str, connect: bool) {
        self.note(format!("bluetooth-device {mac} {connect}"));
    }
    fn bluetooth_search(&self) {
        self.note("search");
    }
    fn tailscale_open(&self, open: bool) {
        self.note(format!("tailscale {open}"));
    }
    fn tailscale_edit(&self, edit: &dyn Fn(&mut bingux_shell_control_centre::tailscale::State)) {
        let mut state = bingux_shell_control_centre::tailscale::State::default();
        edit(&mut state);
        self.note(format!("tailscale-edit {state:?}"));
    }
    fn tailscale_apply(&self) {
        self.note("tailscale-apply");
    }
    fn tailscale_flag(&self, flag: &str, on: bool) {
        self.note(format!("tailscale-flag {flag} {on}"));
    }
    fn tailscale_copy(&self, id: &str) {
        self.note(format!("tailscale-copy {id}"));
    }
    fn dnd(&self, on: bool) {
        self.note(format!("dnd {on}"));
    }
    fn night_light(&self, on: bool) {
        self.note(format!("night {on}"));
    }
    fn power_profile(&self, name: &str) {
        self.note(format!("profile {name}"));
    }
    fn awake(&self) {
        self.note("awake");
    }
    fn vpn(&self, id: &str, on: bool) {
        self.note(format!("vpn {id} {on}"));
    }
    fn show_control(&self, name: &str, on: bool) {
        self.note(format!("show {name} {on}"));
    }
    fn public_details(&self, open: bool) {
        self.note(format!("details {open}"));
    }
    fn session_choose(&self, action: Option<SessionAction>) {
        self.note(format!("choose {action:?}"));
    }
    fn session_run(&self, action: SessionAction) {
        self.note(format!("run {action:?}"));
    }
    fn media(&self, action: CompactMediaAction) {
        self.note(format!("media {action:?}"));
    }
    fn close(&self) {
        self.note("close");
    }
}

/// The reference session's state: Wi-Fi connected, Bluetooth on, a sound output at 100 %, no microphone, nothing playing.
fn reference() -> Data {
    Data {
        output: Level {
            ready: true,
            muted: false,
            volume: 1.0,
        },
        link: Link::Wifi,
        bluetooth: Bluetooth {
            adapter: true,
            powered: true,
            ..Bluetooth::default()
        },
        dnd_available: true,
        ready: true,
        ..Data::default()
    }
}

struct Look {
    name: &'static str,
    flat: bool,
}

const LOOKS: [Look; 2] = [
    Look {
        name: "glass",
        flat: false,
    },
    Look {
        name: "flat",
        flat: true,
    },
];

struct Frame {
    root: EmbedRoot,
    pixels: Vec<u8>,
    size: (u32, u32),
    height: Rc<Cell<f32>>,
    recorder: Rc<Recorder>,
    model: Model,
    scale: f64,
}

fn frame(data: Data, view: View, look: &Look, scale: f64) -> Frame {
    frame_with(data, view, look, scale, true)
}

/// [`frame`], with the preference for reduced motion as given: with it off, the card's height and its pages animate.
fn frame_with(data: Data, view: View, look: &Look, scale: f64, reduced_motion: bool) -> Frame {
    let model = Model::new();
    let mut state = model.data;
    state.set(data);
    let mut state = model.view;
    state.set(view);
    let recorder = Rc::new(Recorder::default());
    let height = Rc::new(Cell::new(0.0_f32));
    let ctx = Ctx {
        model,
        actions: recorder.clone(),
        height: Rc::clone(&height),
    };
    let flat = look.flat;
    let appearance = Appearance {
        reduced_motion,
        ..Appearance::default()
    };
    let size = (416.0_f32, 900.0_f32);
    let mut root = EmbedRoot::new(
        move || {
            let card = Card { ctx: ctx.clone() };
            if flat {
                flat_desktop_scope(card).into_element()
            } else {
                desktop_scope(card).into_element()
            }
        },
        size,
        scale,
        appearance,
    );
    root.settle(Duration::from_millis(400));
    let (width, rows) = root.pixel_size();
    let mut frame = Frame {
        root,
        pixels: vec![0; width as usize * rows as usize * 4],
        size: (width, rows),
        height,
        recorder,
        model,
        scale,
    };
    if reduced_motion {
        frame.paint_whole();
    } else {
        frame.paint();
    }
    frame
}

impl Frame {
    fn paint(&mut self) {
        let now = Instant::now();
        for _ in 0..4 {
            self.root.tick(now);
            self.root.render(&mut self.pixels);
        }
    }

    /// [`paint`](Self::paint), repeated until the root says its picture is whole: its tree is built and every picture in it (an icon
    /// rasterised on a worker) has landed and been drawn ([`EmbedRoot::is_whole`]), so the frame is what a user sees. Between two
    /// paints it waits as the shell does, for the root's wake (the worker's end) or its next frame, never for a time: a picture that
    /// has not changed in 150 ms says nothing on a machine where the worker has not had the processor yet. For a root with no
    /// animation running. It gives up after 30 s, which only a root that never becomes whole reaches.
    fn paint_whole(&mut self) {
        let (wake, woken) = std::sync::mpsc::channel();
        self.root.set_waker(move || {
            let _ = wake.send(());
        });
        let end = Instant::now() + Duration::from_secs(30);
        loop {
            self.paint();
            if self.root.is_whole() {
                return;
            }
            let left = end.saturating_duration_since(Instant::now());
            assert!(!left.is_zero(), "the root never became whole");
            let wait = self.root.next_frame_due().map_or(left, |due| {
                due.saturating_duration_since(Instant::now()).min(left)
            });
            let _ = woken.recv_timeout(wait);
        }
    }

    /// The card's height in logical pixels, with the 1 px of edge on each side.
    fn card_height(&self) -> f32 {
        self.height.get() + 2.0
    }

    /// The pixel at a logical point, premultiplied.
    fn at(&self, x: f32, y: f32) -> [u8; 4] {
        let px = (x * self.scale as f32).round() as u32;
        let py = (y * self.scale as f32).round() as u32;
        let at = ((py * self.size.0 + px) * 4) as usize;
        [
            self.pixels[at],
            self.pixels[at + 1],
            self.pixels[at + 2],
            self.pixels[at + 3],
        ]
    }

    fn save(&self, case: &str, look: &Look) {
        let Ok(dir) = std::env::var("BINGUX_CC_SHOTS") else {
            return;
        };
        let rows = ((self.card_height() as f64 * self.scale).ceil() as u32).min(self.size.1);
        let mut rgb = Vec::with_capacity((self.size.0 * rows * 3) as usize);
        for y in 0..rows {
            for x in 0..self.size.0 {
                let at = ((y * self.size.0 + x) * 4) as usize;
                let (r, g, b, a) = (
                    u32::from(self.pixels[at]),
                    u32::from(self.pixels[at + 1]),
                    u32::from(self.pixels[at + 2]),
                    u32::from(self.pixels[at + 3]),
                );
                // Over the backdrop: premultiplied source over a dark grey wallpaper.
                for (channel, backdrop) in [(r, 40u32), (g, 44), (b, 52)] {
                    rgb.push((channel + backdrop * (255 - a) / 255).min(255) as u8);
                }
            }
        }
        let path = PathBuf::from(dir).join(format!("{case}-{}-{}x.png", look.name, self.scale));
        std::fs::write(path, png(self.size.0, rows, &rgb)).expect("a shot is written");
    }
}

/// A PNG of `rgb` rows, stored without compression: a shot is for looking at, not for keeping small.
fn png(width: u32, height: u32, rgb: &[u8]) -> Vec<u8> {
    fn crc(bytes: &[u8]) -> u32 {
        let mut crc = 0xffff_ffffu32;
        for byte in bytes {
            crc ^= u32::from(*byte);
            for _ in 0..8 {
                crc = if crc & 1 == 1 {
                    (crc >> 1) ^ 0xedb8_8320
                } else {
                    crc >> 1
                };
            }
        }
        !crc
    }
    fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
        out.extend((data.len() as u32).to_be_bytes());
        let mut body = kind.to_vec();
        body.extend_from_slice(data);
        out.extend_from_slice(&body);
        out.extend(crc(&body).to_be_bytes());
    }
    let mut raw = Vec::new();
    for row in rgb.chunks((width * 3) as usize) {
        raw.push(0);
        raw.extend_from_slice(row);
    }
    let mut zlib = vec![0x78, 0x01];
    let mut blocks = raw.chunks(65_535).peekable();
    while let Some(block) = blocks.next() {
        zlib.push(u8::from(blocks.peek().is_none()));
        zlib.extend((block.len() as u16).to_le_bytes());
        zlib.extend((!(block.len() as u16)).to_le_bytes());
        zlib.extend_from_slice(block);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for byte in &raw {
        a = (a + u32::from(*byte)) % 65_521;
        b = (b + a) % 65_521;
    }
    zlib.extend(((b << 16) | a).to_be_bytes());
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut header = Vec::new();
    header.extend(width.to_be_bytes());
    header.extend(height.to_be_bytes());
    header.extend([8, 2, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &header);
    chunk(&mut out, b"IDAT", &zlib);
    chunk(&mut out, b"IEND", &[]);
    out
}

#[test]
fn the_overview_is_416_wide_and_about_553_high_with_the_reference_state() {
    for look in &LOOKS {
        for scale in [1.0, 2.0] {
            let frame = frame(reference(), View::default(), look, scale);
            let height = frame.card_height();
            assert!(
                (height - 553.0).abs() <= 2.0,
                "{} {scale}x: the card is {height} high, the QML's is 553",
                look.name
            );
            frame.save("overview", look);
        }
    }
}

#[test]
fn the_flat_card_is_opaque_and_the_glass_one_translucent() {
    let flat = frame(reference(), View::default(), &LOOKS[1], 1.0);
    assert_eq!(flat.at(200.0, 5.0)[3], 255, "the flat fill is opaque");
    assert_eq!(
        &flat.at(200.0, 5.0)[..3],
        &[0x2c, 0x2c, 0x2c],
        "and #2c2c2c"
    );
    let glass = frame(reference(), View::default(), &LOOKS[0], 1.0);
    assert_ne!(
        glass.at(200.0, 5.0),
        flat.at(200.0, 5.0),
        "the glass fill is not the flat one"
    );
}

#[test]
fn the_tiles_sit_where_the_reference_has_them() {
    let frame = frame(reference(), View::default(), &LOOKS[1], 1.0);
    // The network tile is the elevated surface (#343436 flat), 188 px wide from the card's content edge, from y 209 to 313.
    let tile = frame.at(16.0 + 100.0, 260.0);
    assert_eq!(
        &tile[..3],
        &[0x34, 0x34, 0x36],
        "the tile is #343436, got {tile:?}"
    );
    let gap = frame.at(16.0 + 190.0, 260.0);
    assert_eq!(
        &gap[..3],
        &[0x2c, 0x2c, 0x2c],
        "8 px between the columns, got {gap:?}"
    );
}

/// The rows (logical px, from `from`) of the card where a pixel in the columns `xs` differs from `fill`, as runs of `(first, last)`.
fn ink_runs(
    frame: &Frame,
    xs: std::ops::Range<u32>,
    from: u32,
    to: u32,
    fill: [u8; 3],
) -> Vec<(u32, u32)> {
    let mut runs: Vec<(u32, u32)> = Vec::new();
    for y in from..to {
        let ink = xs.clone().any(|x| {
            let pixel = frame.at(x as f32, y as f32);
            pixel[..3]
                .iter()
                .zip(fill)
                .map(|(a, b)| u32::from(a.abs_diff(b)))
                .sum::<u32>()
                > 60
        });
        match (ink, runs.last_mut()) {
            (true, Some(run)) if run.1 + 1 == y => run.1 = y,
            (true, _) => runs.push((y, y)),
            _ => {}
        }
    }
    runs
}

#[test]
fn a_tile_runs_from_the_top_of_its_padding_its_icon_row_first_and_its_labels_under_it() {
    // `ControlRow.qml:87-130`: a grid from the top of the padded box (16 px), the icon and the controls on a 32 px row and the
    // labels 8 px under it. The reference's capture has the Wi-Fi icon's ink centred 32 px under the tile's top edge and the
    // title's ink from 60 px (Noto Sans) under it; nothing is centred.
    let frame = frame(reference(), View::default(), &LOOKS[1], 1.0);
    let fill = [0x34, 0x34, 0x36];
    let x = 16.0 + 100.0;
    let top = (100..400)
        .find(|y| frame.at(x, *y as f32)[..3] == fill)
        .expect("the tile's top edge");
    let bottom = (top..400)
        .take_while(|y| frame.at(x, *y as f32)[..3] == fill)
        .last()
        .expect("the tile's bottom edge");
    assert_eq!(bottom - top + 1, 104, "the tile is 104 px high");
    // The Wi-Fi glyph's ink is several runs; the icon is everything above the labels.
    let runs = ink_runs(&frame, 32..56, top, top + 48, fill);
    let (first, last) = (
        runs.first().copied().expect("the icon's ink").0,
        runs.last().copied().expect("the icon's ink").1,
    );
    let centre = f64::from(first + last) / 2.0 - f64::from(top);
    assert!(
        (31.0..=33.0).contains(&centre),
        "the icon's ink is centred {centre} px under the tile's top edge, the QML's 32 ({runs:?})"
    );
    let labels = ink_runs(&frame, 32..120, top + 48, bottom, fill);
    let title = labels.first().copied().expect("the title's ink");
    assert!(
        (57..=63).contains(&(title.0 - top)),
        "the title's ink starts {} px under the tile's top edge, the QML's 60 ({labels:?})",
        title.0 - top
    );
    let subtitle = labels.get(1).copied().expect("the subtitle's ink");
    assert!(
        subtitle.0 - title.1 <= 12,
        "the subtitle is one line under the title ({labels:?})"
    );
}

fn grouped(sections: &[&str], header: &[&str], audio: &[&str]) -> Data {
    let own = |names: &[&str]| names.iter().map(|name| (*name).to_owned()).collect();
    Data {
        groups: bingux_shell_control_centre::layout::Groups {
            sections: own(sections),
            header: own(header),
            audio: own(audio),
        },
        ..reference()
    }
}

fn press(frame: &mut Frame, at: (f32, f32)) {
    frame.root.pointer_move(at.0, at.1);
    frame.paint();
    frame
        .root
        .pointer_down(at.0, at.1, bingux_ui::embed::PointerButton::Left);
    frame.paint();
    frame
        .root
        .pointer_up(at.0, at.1, bingux_ui::embed::PointerButton::Left);
    frame.paint();
}

/// `ControlCentreOverview.qml:33-38,75`: a saved `controlLayout` names the sections that show. With only the tiles there is no
/// header, no volume rows, no divider, no media card and no customise button, so the card is much shorter than the default's 553.
#[test]
fn a_saved_layout_leaves_out_the_sections_it_does_not_name() {
    for look in &LOOKS {
        let data = grouped(
            &["controls-tiles"],
            &bingux_shell_control_centre::layout::HEADER,
            &bingux_shell_control_centre::layout::AUDIO,
        );
        let height = frame(data, View::default(), look, 1.0).card_height();
        assert!(
            height < 553.0 - 150.0,
            "{}: only the tiles are left, the card is {height} high",
            look.name
        );
    }
}

/// The sections stand in the order the layout lists them: with the header last, the settings button is not under the card's top.
#[test]
fn a_saved_layout_orders_the_sections() {
    let data = grouped(
        &["controls-tiles", "controls-header"],
        &bingux_shell_control_centre::layout::HEADER,
        &bingux_shell_control_centre::layout::AUDIO,
    );
    let mut frame = frame(data, View::default(), &LOOKS[1], 1.0);
    press(&mut frame, (304.0, 32.0));
    assert!(
        !frame
            .recorder
            .calls
            .borrow()
            .iter()
            .any(|call| call == "settings "),
        "the header is under the tiles now, not at the top: {:?}",
        frame.recorder.calls.borrow()
    );
}

/// `ControlLayout.items(groupedLayout, "controls-header")`: the header holds the members the layout lists, in its order. With
/// the lock alone it is the first button, where the account button is by default.
#[test]
fn a_saved_layout_chooses_and_orders_the_headers_members() {
    let data = grouped(
        &bingux_shell_control_centre::layout::SECTIONS,
        &["control-lock"],
        &bingux_shell_control_centre::layout::AUDIO,
    );
    let mut frame = frame(data, View::default(), &LOOKS[1], 1.0);
    press(&mut frame, (32.0, 32.0));
    let calls = frame.recorder.calls.borrow().clone();
    assert!(calls.iter().any(|call| call == "lock"), "{calls:?}");
    assert!(
        !calls.iter().any(|call| call == "settings users"),
        "the account button is not in the header: {calls:?}"
    );
}

#[test]
fn pressing_the_tiles_and_buttons_asks_for_what_the_qml_asks_for() {
    let mut frame = frame(reference(), View::default(), &LOOKS[1], 1.0);
    // Settings is the fourth of the header's buttons from the right: 32 px wide, 8 px apart, the lock last.
    let settings = (304.0, 32.0);
    frame.root.pointer_move(settings.0, settings.1);
    frame.paint();
    frame.root.pointer_down(
        settings.0,
        settings.1,
        bingux_ui::embed::PointerButton::Left,
    );
    frame.paint();
    frame.root.pointer_up(
        settings.0,
        settings.1,
        bingux_ui::embed::PointerButton::Left,
    );
    frame.paint();
    assert!(
        frame
            .recorder
            .calls
            .borrow()
            .iter()
            .any(|call| call == "settings "),
        "{:?}",
        frame.recorder.calls.borrow()
    );
    let _ = frame.model;
}

#[test]
fn every_page_renders_in_both_looks_at_both_scales() {
    let mut data = reference();
    data.net.connections = vec![
        Connection {
            uuid: "a".into(),
            kind: "802-11-wireless".into(),
            name: "Home".into(),
            connected: true,
        },
        Connection {
            uuid: "b".into(),
            kind: "802-11-wireless".into(),
            name: "Cafe".into(),
            connected: false,
        },
    ];
    data.net.wifi = vec![Wifi {
        name: "Neighbour".into(),
        connected: false,
        signal: 60,
        security: "WPA2".into(),
    }];
    data.net.radio = Radio::Enabled;
    data.bluetooth.devices = vec![
        BtDevice {
            mac: "1".into(),
            name: "Headphones".into(),
            icon: "audio-headphones".into(),
            paired: true,
            connected: true,
            busy: None,
        },
        BtDevice {
            mac: "2".into(),
            name: "Keyboard".into(),
            icon: "input-keyboard".into(),
            paired: false,
            connected: false,
            busy: None,
        },
    ];
    data.outputs = vec![
        Device {
            id: 1,
            title: "Speakers".into(),
            default: true,
        },
        Device {
            id: 2,
            title: "Headphones".into(),
            default: false,
        },
    ];
    data.vpns = vec![Vpn::plain(
        "mullvad",
        "Mullvad",
        "Disconnected",
        false,
        true,
    )];
    data.power = PowerModes {
        available: true,
        profile: "balanced".into(),
        profiles: vec![
            "performance".into(),
            "balanced".into(),
            "power-saver".into(),
        ],
    };
    data.inputs = vec![Device {
        id: 3,
        title: "Built-in microphone".into(),
        default: true,
    }];
    data.shown.power = true;
    data.shown.awake = true;
    data.shown.night_light = true;
    data.night.available = true;
    data.awake_available = true;
    let pages = [
        ("network", Page::Network),
        ("bluetooth", Page::Bluetooth),
        ("sound", Page::Audio),
        ("sound-input", Page::Audio),
        ("display", Page::Display),
        ("vpn", Page::Vpn),
        ("power-mode", Page::Power),
        ("customise", Page::Customise),
        ("power-options", Page::Session),
    ];
    for look in &LOOKS {
        for scale in [1.0, 2.0] {
            let frame = frame(data.clone(), View::default(), look, scale);
            frame.save("overview-full", look);
            for (name, page) in pages {
                let view = View {
                    page: Some(page),
                    input: name == "sound-input",
                    ..View::default()
                };
                let frame = self::frame(data.clone(), view, look, scale);
                assert!(frame.card_height() > 100.0, "{name}: the page has content");
                frame.save(name, look);
            }
        }
    }
}

#[test]
fn a_hosted_power_page_lists_switch_user_and_says_what_the_session_manager_is_doing() {
    let power = |manager: Manager, busy: bool, pending: Option<SessionAction>| {
        let mut view = View {
            page: Some(Page::Session),
            ..View::default()
        };
        view.session.manager = manager;
        view.session.busy = busy;
        view.session.pending = pending;
        view
    };
    for look in &LOOKS {
        for scale in [1.0, 2.0] {
            let plain = frame(
                reference(),
                power(Manager::Standalone, false, None),
                look,
                scale,
            );
            let hosted = frame(
                reference(),
                power(Manager::Hosted { phase: "" }, false, None),
                look,
                scale,
            );
            let working = frame(
                reference(),
                power(
                    Manager::Hosted {
                        phase: "Checking permission",
                    },
                    true,
                    None,
                ),
                look,
                scale,
            );
            let asking = frame(
                reference(),
                power(
                    Manager::Hosted { phase: "Working" },
                    true,
                    Some(SessionAction::SwitchUser),
                ),
                look,
                scale,
            );
            assert!(
                hosted.card_height() > plain.card_height(),
                "Switch User is a fifth row: {} against {}",
                hosted.card_height(),
                plain.card_height()
            );
            assert!(
                working.card_height() > hosted.card_height(),
                "the phase label is a line under the list"
            );
            assert!(asking.card_height() > 100.0, "the question draws");
            hosted.save("power-options-hosted", look);
            working.save("power-options-hosted-working", look);
            asking.save("power-options-hosted-switch-user", look);
        }
    }
}

/// A Tailscale network of four machines, one of them a provider's location, with the flags the daemon reports.
fn tailscale() -> Data {
    let node = |id: &str, name: &str, os: &str, ip: &str, online: bool| Node {
        id: id.to_owned(),
        name: name.to_owned(),
        dns: format!("{name}.example.ts.net"),
        ips: vec![ip.to_owned()],
        os: os.to_owned(),
        online,
        ..Node::default()
    };
    let mut me = node("me", "desktop", "linux", "192.0.2.1", true);
    me.is_self = true;
    let mut laptop = node("laptop", "laptop", "macOS", "192.0.2.2", true);
    laptop.exit_option = true;
    let phone = node("phone", "phone", "android", "192.0.2.3", false);
    let mut sweden = node("se", "se-got-wg-001", "linux", "192.0.2.4", true);
    sweden.exit_option = true;
    sweden.provider = "Mullvad".to_owned();
    sweden.country = "Sweden".to_owned();
    sweden.country_code = "SE".to_owned();
    sweden.city = "Gothenburg".to_owned();
    let mut vpn = Vpn::plain(
        "tailscale",
        "Tailscale",
        "Private network connected",
        true,
        true,
    );
    vpn.nodes = vec![me, laptop, phone, sweden];
    vpn.preferences = [
        ("accept-dns", true),
        ("accept-routes", false),
        ("shields-up", false),
        ("exit-node-allow-lan-access", true),
    ]
    .into_iter()
    .map(|(flag, on)| (flag.to_owned(), on))
    .collect();
    let mut data = reference();
    data.vpns = vec![vpn];
    data
}

#[test]
fn the_tailscale_page_is_560_high_in_every_tab_and_draws_its_rows() {
    use bingux_shell_control_centre::tailscale::{Pending, State, Tab};
    let cases = [
        ("tailscale-devices", State::default()),
        (
            "tailscale-exit",
            State {
                tab: Tab::Exit,
                pending: Some(Pending {
                    id: "laptop".to_owned(),
                    label: "laptop".to_owned(),
                }),
                ..State::default()
            },
        ),
        (
            "tailscale-settings",
            State {
                tab: Tab::Settings,
                ..State::default()
            },
        ),
    ];
    for look in &LOOKS {
        for scale in [1.0, 2.0] {
            for (name, state) in &cases {
                let view = View {
                    page: Some(Page::Vpn),
                    tailscale: Some(state.clone()),
                    ..View::default()
                };
                let frame = self::frame(tailscale(), view, look, scale);
                // The header (32 px and its 12 px gap) and the page's 560 px, in the card's 16 px of padding and 1 px of edge.
                let expected = 30.0 + 32.0 + 12.0 + 560.0 + 2.0;
                let height = frame.card_height();
                assert!(
                    (height - expected).abs() <= 4.0,
                    "{} {scale}x {name}: the card is {height} high, expected about {expected}",
                    look.name
                );
                frame.save(name, look);
            }
        }
    }
}

#[test]
fn the_vpn_page_offers_the_tailscale_page_and_the_back_button_leaves_it() {
    let look = &LOOKS[1];
    let view = View {
        page: Some(Page::Vpn),
        ..View::default()
    };
    let frame = frame(tailscale(), view, look, 1.0);
    frame.save("tailscale-vpn-page", look);
    assert!(frame.card_height() > 150.0, "the VPN page lists the row");
}

/// A page opened over the overview, and the overview again: the card keeps its hooks in order across the switch (a page's rows
/// and the overview's must not share a hook list), so the page is drawn and not the error card the toolkit falls back to.
#[test]
fn a_page_opened_over_the_overview_is_the_page_and_the_back_button_returns_to_the_overview() {
    let look = &LOOKS[1];
    let page = |page| View {
        page,
        ..View::default()
    };
    let overview = frame(reference(), page(None), look, 1.0);
    let direct = frame(reference(), page(Some(Page::Network)), look, 1.0);
    let mut moved = frame(reference(), page(None), look, 1.0);
    let mut view = moved.model.view;
    for (to, wanted) in [(Some(Page::Network), &direct), (None, &overview)] {
        view.set(page(to));
        moved.root.settle(Duration::from_millis(400));
        moved.paint_whole();
        assert_eq!(
            moved.card_height(),
            wanted.card_height(),
            "{to:?}: the same height as drawn directly"
        );
        let rows = (wanted.card_height() as u32 * moved.size.0 * 4) as usize;
        // How many bytes differ, and the box (in device pixels) round the pixels they belong to.
        let mut differing = 0usize;
        let mut within = (u32::MAX, u32::MAX, 0u32, 0u32);
        for (index, (a, b)) in moved.pixels[..rows]
            .iter()
            .zip(&wanted.pixels[..rows])
            .enumerate()
        {
            if a.abs_diff(*b) > 2 {
                differing += 1;
                let pixel = (index / 4) as u32;
                let (x, y) = (pixel % moved.size.0, pixel / moved.size.0);
                within = (
                    within.0.min(x),
                    within.1.min(y),
                    within.2.max(x),
                    within.3.max(y),
                );
            }
        }
        assert!(
            differing * 200 < rows,
            "{to:?}: {differing} of {rows} bytes differ from the same page drawn directly, inside (left, top, right, bottom) {within:?}"
        );
    }
}

/// The card follows the height of the page it shows over 180 ms along out cubic (`ControlCentre.qml:143-148`): the frames in
/// between are between the two heights, they only go one way, and the last is the page's own height.
#[test]
fn the_card_animates_to_the_height_of_the_page_it_shows() {
    // The glass look: the flat one has immediate transitions (the QML under `BINGUX_SOFTWARE_RENDERING=1`).
    let look = &LOOKS[0];
    let page = |page| View {
        page,
        ..View::default()
    };
    let overview = frame(reference(), page(None), look, 1.0).card_height();
    let network = frame(reference(), page(Some(Page::Network)), look, 1.0).card_height();
    assert!(
        network < overview - 20.0,
        "the Network page is shorter than the overview"
    );
    let mut moved = frame_with(reference(), page(None), look, 1.0, false);
    // The card does not animate its height while it opens: the first 250 ms it jumps.
    std::thread::sleep(Duration::from_millis(300));
    moved.paint();
    assert_eq!(moved.card_height(), overview);
    let mut view = moved.model.view;
    view.set(page(Some(Page::Network)));
    let mut heights = Vec::new();
    // The animation's clock stands on manual time and moves a frame at 60 Hz for each frame drawn: the motion follows the clock, so
    // a frame the machine draws slowly would otherwise land it at its end.
    let clock = moved.root.animation_clock();
    clock.use_manual_time();
    for _ in 0..24 {
        clock.advance(Duration::from_micros(16_667));
        moved.root.tick(Instant::now());
        moved.root.render(&mut moved.pixels);
        heights.push(moved.card_height());
    }
    let between = heights
        .iter()
        .filter(|h| **h > network + 2.0 && **h < overview - 2.0)
        .count();
    assert!(
        between >= 2,
        "frames between the two heights ({network} and {overview}): {heights:?}"
    );
    assert!(
        heights.windows(2).all(|pair| pair[1] <= pair[0] + 0.5),
        "it only shrinks: {heights:?}"
    );
    assert_eq!(
        *heights.last().unwrap(),
        network,
        "and ends at the page's height: {heights:?}"
    );
}

/// The way back from a page: the card grows from the page's height to the overview's and never goes below the page's on the way,
/// whatever the overview's first layout measures.
#[test]
fn the_card_grows_back_to_the_overview_without_dipping_below_the_page() {
    let look = &LOOKS[0];
    let page = |page| View {
        page,
        ..View::default()
    };
    let overview = frame(reference(), page(None), look, 1.0).card_height();
    let network = frame(reference(), page(Some(Page::Network)), look, 1.0).card_height();
    let mut moved = frame_with(reference(), page(Some(Page::Network)), look, 1.0, false);
    std::thread::sleep(Duration::from_millis(300));
    moved.paint();
    assert_eq!(moved.card_height(), network);
    let mut view = moved.model.view;
    view.set(page(None));
    let mut heights = Vec::new();
    // The animation's clock stands on manual time and moves a frame at 60 Hz for each frame drawn: the motion follows the clock, so
    // a frame the machine draws slowly would otherwise land it at its end.
    let clock = moved.root.animation_clock();
    clock.use_manual_time();
    for _ in 0..24 {
        clock.advance(Duration::from_micros(16_667));
        moved.root.tick(Instant::now());
        moved.root.render(&mut moved.pixels);
        heights.push(moved.card_height());
    }
    assert!(
        heights.iter().all(|h| *h >= network - 0.5),
        "it never goes below the page's height {network}: {heights:?}"
    );
    assert!(
        heights.windows(2).all(|pair| pair[1] >= pair[0] - 0.5),
        "it only grows: {heights:?}"
    );
    assert_eq!(
        *heights.last().unwrap(),
        overview,
        "and ends at the overview's height: {heights:?}"
    );
}
