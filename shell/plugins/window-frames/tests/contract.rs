//! Contract tests of the window-frames plugin: what its frames ask of the compositor's tree, and the bar it paints, with no
//! compositor in the way.
//!
//! The plugin's choices live in [`model`] and [`gesture`], which touch no tree, and the bar is a bingux-ui root ([`bar`]) the host
//! drives through [`bingux_shell_host::Content`]. These tests run them as the plugin does: a window's facts change and the model
//! says what to write; the bar's content is fed the compositor's pointer events, ticked and painted, and a recording sink hears what
//! it asks of the window. They assert what pixels in a session cannot show: that the bar is the title-only header of an application
//! window to the pixel, that its height is the layout's and not a number, that a resize writes places and nothing is painted at
//! rest, and where the handles reach. The session tests (`tests/desktop/session/test_window_frames.py`) load the library into a real
//! compositor.
//!
//! [`model`]: bingux_shell_window_frames::model
//! [`gesture`]: bingux_shell_window_frames::gesture
//! [`bar`]: bingux_shell_window_frames::bar

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use bingux_shell_host::{Button, Caps, Content, Frame, Input};
use bingux_shell_window_frames::bar::{Bar, Sink};
use bingux_shell_window_frames::history::{History, MOST, Seen};
use bingux_shell_window_frames::model::{
    Facts, FrameModel, Handle, HandlePins, Part, Prop, Update, Write,
};
use bingux_ui::embed::view::{IntoElement, rect};
use bingux_ui::embed::{Appearance, EmbedRoot, Scheme, TitlebarClick, WindowRequest};
use bingux_ui::shell::{HeaderBar, Screen, WindowControls};
use bingux_ui::style::{Dim, SizeClass};

const SCHEMES: [Scheme; 2] = [Scheme::PreferDark, Scheme::PreferLight];

fn appearance(scheme: Scheme) -> Appearance {
    Appearance {
        scheme,
        reduced_motion: true,
        ..Appearance::default()
    }
}

/// Asserts two pictures (RGBA rows, `width` pixels wide) are the same, and says where they differ when they are not: how many
/// pixels, the box they lie in and the first one, instead of printing both pictures.
#[track_caller]
fn assert_same_pixels(left: &[u8], right: &[u8], width: usize, what: &str) {
    assert_eq!(
        left.len(),
        right.len(),
        "{what}: the pictures are not the same size"
    );
    let differing: Vec<usize> = (0..left.len() / 4)
        .filter(|at| left[at * 4..at * 4 + 4] != right[at * 4..at * 4 + 4])
        .collect();
    if let Some(&first) = differing.first() {
        let (columns, rows): (Vec<_>, Vec<_>) =
            differing.iter().map(|at| (at % width, at / width)).unzip();
        panic!(
            "{what}: {} pixels differ, in columns {}..={} and rows {}..={}; the first at ({}, {}): {:?} against {:?}",
            differing.len(),
            columns.iter().min().unwrap_or(&0),
            columns.iter().max().unwrap_or(&0),
            rows.iter().min().unwrap_or(&0),
            rows.iter().max().unwrap_or(&0),
            first % width,
            first / width,
            &left[first * 4..first * 4 + 4],
            &right[first * 4..first * 4 + 4],
        );
    }
}

fn facts(width: f64, height: f64, chrome: f64) -> Facts {
    Facts {
        width,
        height,
        fullscreen: false,
        maximised: false,
        tiled: false,
        reach: 20.0,
        chrome,
    }
}

fn writes_of(update: &Update, part: Part) -> Vec<(&'static str, Prop)> {
    update
        .writes
        .iter()
        .filter(|write| write.part == part)
        .map(|Write { key, value, .. }| (*key, value.clone()))
        .collect()
}

fn num(update: &Update, part: Part, key: &str) -> Option<f64> {
    update.writes.iter().rev().find_map(|write| {
        match (&write.value, write.part == part && write.key == key) {
            (Prop::Num(value), true) => Some(*value),
            _ => None,
        }
    })
}

// ---- the model -------------------------------------------------------------------------------------------------------------

#[test]
fn a_new_frame_writes_the_bar_size_the_inset_and_every_handle_once() {
    let mut model = FrameModel::new();
    let update = model.update(&facts(500.0, 320.0, 33.0));
    assert_eq!(
        update.bar,
        Some((500.0, 33.0)),
        "the bar is as wide as the window and as tall as the chrome"
    );
    assert_eq!(
        update.inset,
        Some(33.0),
        "the window's layout leaves the chrome's height above the content"
    );
    assert_eq!(
        writes_of(&update, Part::Bar),
        vec![("visible", Prop::Bool(true)), ("y", Prop::Num(-33.0))],
        "the bar is visible and its top is the chrome above the content"
    );
    for at in 0..8 {
        let keys: Vec<_> = writes_of(&update, Part::Handle(at))
            .into_iter()
            .map(|(key, _)| key)
            .collect();
        assert_eq!(
            keys,
            ["pin", "pin_offset", "x", "y", "width", "height", "visible"],
            "handle {at}: its pins, its own place and size, and whether it shows"
        );
    }
    let quiet = model.update(&facts(500.0, 320.0, 33.0));
    assert_eq!(quiet, Update::default(), "the same facts write nothing");
}

#[test]
fn a_bar_that_gets_its_height_after_it_was_made_is_moved_above_the_content() {
    // A root made while the host's fonts warm has no layout, so the first update knows no chrome: the bar is as tall as nothing and its
    // top is the content's. The chrome the root gives later is where the bar's top goes, as well as how tall it is and how much room
    // the window's layout leaves.
    let mut model = FrameModel::new();
    let first = model.update(&facts(500.0, 320.0, 0.0));
    assert_eq!(num(&first, Part::Bar, "y"), Some(0.0));
    assert_eq!(first.inset, Some(0.0));
    let later = model.update(&facts(500.0, 320.0, 33.0));
    assert_eq!(
        num(&later, Part::Bar, "y"),
        Some(-33.0),
        "the bar's top follows the chrome, so the bar is over the room the window left and not over its content"
    );
    assert_eq!(later.bar, Some((500.0, 33.0)));
    assert_eq!(later.inset, Some(33.0));
    assert_eq!(
        num(&model.update(&facts(620.0, 320.0, 33.0)), Part::Bar, "y"),
        None,
        "and a resize that leaves the chrome alone does not write it again"
    );
}

#[test]
fn a_resize_writes_the_bar_width_and_nothing_else() {
    // The bar and the handles keep to the window's edges, so the compositor places them in the frame that shows the new size: a
    // resize writes no place for any of them. The bar's root is given its new width to paint for.
    let mut model = FrameModel::new();
    model.update(&facts(500.0, 320.0, 33.0));
    let update = model.update(&facts(620.0, 320.0, 33.0));
    assert_eq!(update.bar, Some((620.0, 33.0)));
    assert_eq!(
        update.inset, None,
        "the inset does not change with the width"
    );
    assert!(
        update.writes.is_empty(),
        "no node is written for a new width"
    );
    let taller = model.update(&facts(620.0, 400.0, 33.0));
    assert_eq!(taller, Update::default(), "nor for a new height");
}

#[test]
fn the_handles_are_pinned_where_the_chrome_says_the_frame_starts() {
    // The same facts at a taller chrome: the frame starts higher, and the pins of the handles follow it. Nothing here names a size.
    for chrome in [33.0, 65.0] {
        let mut model = FrameModel::new();
        let update = model.update(&facts(500.0, 320.0, chrome));
        assert_eq!(update.inset, Some(chrome));
        assert_eq!(
            num(&update, Part::Handle(0), "y"),
            Some(-chrome - 20.0),
            "the top handle sits over the bar"
        );
        let side = Handle::Right.pins(-chrome, 20.0);
        assert_eq!(side.edges, ["right", "top", "bottom"]);
        assert_eq!(
            side.offset,
            [0.0, -chrome, -20.0, 0.0],
            "the side handles start at the top of the bar and reach 20 outside the right edge"
        );
        assert_eq!(
            writes_of(&update, Part::Handle(3))[..2],
            [
                (
                    "pin",
                    Prop::Texts(vec!["right".into(), "top".into(), "bottom".into()])
                ),
                ("pin_offset", Prop::List(vec![0.0, -chrome, -20.0, 0.0]))
            ]
        );
    }
}

/// Where the compositor puts a node pinned as `pins` says, in a window `width` by `height` (`pins.rs` of Gnoblin's compositor
/// backend): on each axis two pinned edges fix the place and the size, one fixes the place and the size stays the node's own, and none
/// leaves both.
fn worked_out(pins: &HandlePins, width: f64, height: f64) -> [f64; 4] {
    let has = |edge: &str| pins.edges.iter().any(|pinned| pinned == edge);
    let axis =
        |room: f64, near: (bool, f64), far: (bool, f64), own: (f64, f64)| match (near.0, far.0) {
            (true, true) => (near.1, (room - near.1 - far.1).max(0.0)),
            (true, false) => (near.1, own.1),
            (false, true) => (room - far.1 - own.1, own.1),
            (false, false) => own,
        };
    let (left, top, right, bottom) = (
        pins.offset[0],
        pins.offset[1],
        pins.offset[2],
        pins.offset[3],
    );
    let [x, y, own_width, own_height] = pins.own;
    let (x, width) = axis(
        width,
        (has("left"), left),
        (has("right"), right),
        (x, own_width),
    );
    let (y, height) = axis(
        height,
        (has("top"), top),
        (has("bottom"), bottom),
        (y, own_height),
    );
    [x, y, width, height]
}

#[test]
fn a_pinned_handle_is_where_the_window_size_puts_it_at_every_size() {
    for handle in Handle::ALL {
        for (width, height, chrome, reach) in [
            (500.0, 320.0, 33.0, 20.0),
            (1024.0, 740.0, 65.0, 6.0),
            (64.0, 30.0, 33.0, 20.0),
        ] {
            let pins = handle.pins(-chrome, reach);
            assert_eq!(
                worked_out(&pins, width, height),
                handle.rect(width, height, -chrome, reach),
                "{handle:?} of a window {width} by {height}, chrome {chrome}, reach {reach}"
            );
        }
    }
}

#[test]
fn a_maximised_window_has_no_handles_and_a_fullscreen_one_no_bar_and_no_room_for_one() {
    let mut model = FrameModel::new();
    model.update(&facts(500.0, 320.0, 33.0));
    let maximised = model.update(&Facts {
        maximised: true,
        ..facts(500.0, 320.0, 33.0)
    });
    for at in 0..8 {
        assert_eq!(
            writes_of(&maximised, Part::Handle(at)),
            vec![("visible", Prop::Bool(false))]
        );
    }
    assert_eq!(maximised.inset, None, "a maximised window keeps its bar");
    let fullscreen = model.update(&Facts {
        maximised: true,
        fullscreen: true,
        ..facts(500.0, 320.0, 33.0)
    });
    assert_eq!(
        writes_of(&fullscreen, Part::Bar),
        vec![("visible", Prop::Bool(false))]
    );
    assert_eq!(fullscreen.inset, Some(0.0), "and the room goes");
    let back = model.update(&facts(500.0, 320.0, 33.0));
    assert_eq!(back.inset, Some(33.0));
    assert_eq!(
        writes_of(&back, Part::Bar),
        vec![("visible", Prop::Bool(true))]
    );
    let tiled = model.update(&Facts {
        tiled: true,
        ..facts(500.0, 320.0, 33.0)
    });
    assert_eq!(
        writes_of(&tiled, Part::Handle(0)),
        vec![("visible", Prop::Bool(false))],
        "a tiled window has none either"
    );
}

#[test]
fn the_handles_reach_outside_the_window_and_resize_reach_moves_them() {
    let mut model = FrameModel::new();
    model.update(&facts(500.0, 320.0, 33.0));
    let narrow = model.update(&Facts {
        reach: 6.0,
        ..facts(500.0, 320.0, 33.0)
    });
    assert_eq!(num(&narrow, Part::Handle(3), "width"), Some(6.0));
    assert_eq!(narrow.bar, None, "the reach does not touch the bar");
    assert_eq!(
        Handle::Right.rect(500.0, 320.0, -33.0, 6.0),
        [500.0, -33.0, 6.0, 353.0]
    );
    assert_eq!(
        Handle::TopLeft.rect(500.0, 320.0, -33.0, 20.0),
        [-20.0, -53.0, 20.0, 20.0]
    );
    assert_eq!(Handle::BottomRight.cursor(), "se-resize");
}

// ---- the bar ----------------------------------------------------------------------------------------------------------------

/// What a bar hears, in order: the pointer events of the compositor, then the tree's requests.
#[derive(Default)]
struct Recorder {
    heard: RefCell<Vec<String>>,
    requests: RefCell<Vec<WindowRequest>>,
}

impl Sink for Recorder {
    fn input(&self, input: &Input) {
        let line = match input {
            Input::PointerButton {
                pressed, button, ..
            } => format!("{button:?} {}", if *pressed { "down" } else { "up" }),
            Input::PointerMove { .. } => "move".to_owned(),
            Input::PointerEnter { .. } => "enter".to_owned(),
            Input::PointerLeave => "leave".to_owned(),
            other => format!("{other:?}"),
        };
        self.heard.borrow_mut().push(line);
    }

    fn request(&self, request: WindowRequest) {
        self.requests.borrow_mut().push(request);
    }

    fn laid_out(&self) {
        self.heard.borrow_mut().push("laid out".to_owned());
    }
}

const WIDTH: f64 = 500.0;
const FRAME: Duration = Duration::from_millis(16);

/// How long a root shows nothing before it is at rest. An icon is rasterised on a worker and lands some milliseconds after the
/// frame that asked for it, with empty frames between, and an animation can wait a frame on a busy machine: three quiet frames
/// in a row are not rest.
const QUIET: Duration = Duration::from_millis(250);

/// Runs `frame` (a tick and a paint, true when there was nothing to show) every frame until it has said so for [`QUIET`].
fn until_quiet(mut frame: impl FnMut() -> bool) {
    let mut quiet_since: Option<Instant> = None;
    for _ in 0..400 {
        if frame() {
            if quiet_since.get_or_insert_with(Instant::now).elapsed() >= QUIET {
                return;
            }
        } else {
            quiet_since = None;
        }
        std::thread::sleep(FRAME);
    }
}

/// A bar as the host paints it: the plugin's handle, the content, the picture it paints into and the sink that hears it.
struct Rig {
    bar: Bar,
    content: Box<dyn Content>,
    frame: Frame,
    sink: Rc<Recorder>,
}

impl Rig {
    fn new(scheme: Scheme, scale: f64) -> Self {
        let sink = Rc::new(Recorder::default());
        let (bar, mut content) = Bar::new(
            "Terminal",
            WIDTH as f32,
            sink.clone(),
            Caps::default(),
            appearance(scheme),
        );
        let chrome = f64::from(bar.chrome());
        content.resize(WIDTH, chrome, scale, &Caps::default());
        let frame = Frame::new(
            (WIDTH * scale).round() as u32,
            (chrome * scale).round() as u32,
        );
        let mut rig = Self {
            bar,
            content,
            frame,
            sink,
        };
        rig.settle();
        rig
    }

    /// Ticks and paints until the bar has shown nothing for [`QUIET`].
    fn settle(&mut self) {
        until_quiet(|| {
            self.content.tick(Instant::now());
            self.content.render(&mut self.frame).is_empty()
        });
    }

    fn shown(&self) -> Vec<u8> {
        self.frame.rows().to_vec()
    }

    fn pointer(&mut self, x: f64, y: f64, button: Button, pressed: bool) {
        self.content.input(&Input::PointerButton {
            x,
            y,
            button,
            pressed,
        });
    }

    /// A press and release of `button` at (x, y), and what the tree asked of the window.
    fn click(&mut self, x: f64, y: f64, button: Button) -> Vec<WindowRequest> {
        self.content.input(&Input::PointerMove { x, y });
        self.content.tick(Instant::now());
        self.pointer(x, y, button, true);
        self.pointer(x, y, button, false);
        self.content.tick(Instant::now());
        std::mem::take(&mut *self.sink.requests.borrow_mut())
    }

    fn button_centre(&self, at: usize) -> (f64, f64) {
        let [x, y, w, h] = self.bar.buttons()[at].rect;
        (f64::from(x + w / 2.0), f64::from(y + h / 2.0))
    }
}

/// The titlebar an application draws for a title-only window, in a root of its own at the same size: what the frame must equal.
fn app_header(scheme: Scheme, scale: f64, chrome: f32, active: bool) -> Vec<u8> {
    let mut root = EmbedRoot::new(
        || {
            Screen::new(
                HeaderBar::new("Terminal")
                    .slim(true)
                    .trailing(WindowControls),
            )
            .content(rect())
            .into_element()
        },
        (WIDTH as f32, chrome),
        scale,
        appearance(scheme),
    );
    root.set_waker(|| {});
    root.set_window_active(active);
    let mut pixels = vec![0; root.pixel_buffer_len()];
    until_quiet(|| {
        root.tick(Instant::now());
        root.render(&mut pixels).is_empty()
    });
    pixels
}

#[test]
fn the_bar_is_the_title_only_header_of_an_application_window_to_the_pixel() {
    for scheme in SCHEMES {
        for scale in [1.0, 2.0] {
            let rig = Rig::new(scheme, scale);
            let reference = app_header(scheme, scale, rig.bar.chrome(), true);
            assert_same_pixels(
                &rig.shown(),
                &reference,
                (WIDTH * scale) as usize,
                &format!("{scheme:?} at {scale}x: the frame is the app's header"),
            );
        }
    }
}

#[test]
fn the_bar_height_is_what_the_layout_gave_the_header_and_its_hairline() {
    let rig = Rig::new(Scheme::PreferDark, 1.0);
    assert_eq!(
        rig.bar.chrome(),
        Dim::TitleBar.px_in(SizeClass::Regular) + Dim::Hairline.px_in(SizeClass::Regular),
        "the slim header's token and the hairline of a screen, laid out"
    );
}

#[test]
fn a_window_that_loses_the_keyboard_dims_and_one_that_has_it_again_is_as_it_was() {
    for scheme in SCHEMES {
        for scale in [1.0, 2.0] {
            let mut rig = Rig::new(scheme, scale);
            let lit = rig.shown();
            assert!(rig.bar.set_active(false));
            rig.settle();
            let dim = rig.shown();
            assert_ne!(dim, lit, "{scheme:?} at {scale}x: the title and glyphs dim");
            assert_same_pixels(
                &dim,
                &app_header(scheme, scale, rig.bar.chrome(), false),
                (WIDTH * scale) as usize,
                &format!(
                    "{scheme:?} at {scale}x: and it is what a header bar draws for an inactive window"
                ),
            );
            assert!(rig.bar.set_active(true));
            rig.settle();
            assert_same_pixels(
                &rig.shown(),
                &lit,
                (WIDTH * scale) as usize,
                &format!(
                    "{scheme:?} at {scale}x: a window that has the keyboard again is as it was"
                ),
            );
        }
    }
}

#[test]
fn a_maximised_window_shows_the_restore_button() {
    let mut rig = Rig::new(Scheme::PreferDark, 1.0);
    let labels =
        |rig: &Rig| -> Vec<String> { rig.bar.buttons().into_iter().map(|b| b.label).collect() };
    let before = labels(&rig);
    assert_eq!(before.len(), 3);
    let lit = rig.shown();
    assert!(rig.bar.set_maximised(true));
    rig.settle();
    let after = labels(&rig);
    assert_ne!(
        before[1], after[1],
        "the maximise button is the restore button"
    );
    assert_eq!((&before[0], &before[2]), (&after[0], &after[2]));
    assert_ne!(rig.shown(), lit);
    assert!(rig.bar.set_maximised(false));
    rig.settle();
    assert_eq!(labels(&rig), before);
    assert_eq!(rig.shown(), lit);
}

#[test]
fn a_new_title_is_drawn_and_labelled_and_the_buttons_stay_where_they_are() {
    let mut rig = Rig::new(Scheme::PreferDark, 1.0);
    let (lit, buttons) = (rig.shown(), rig.bar.buttons());
    assert!(rig.bar.set_title("A much longer title than the first"));
    rig.settle();
    assert_ne!(rig.shown(), lit, "the title is drawn");
    assert_eq!(
        rig.content.label(),
        "A much longer title than the first",
        "and is the node's label"
    );
    assert_eq!(rig.bar.buttons(), buttons);
}

#[test]
fn a_bar_at_rest_paints_nothing_and_asks_for_no_frame() {
    let mut rig = Rig::new(Scheme::PreferDark, 2.0);
    rig.content.tick(Instant::now());
    assert!(
        rig.content.render(&mut rig.frame).is_empty(),
        "nothing changed, nothing to write"
    );
    assert_eq!(rig.content.next_frame_due(), None, "and no frame is due");
}

#[test]
fn the_buttons_are_at_the_header_tokens_places_and_named_for_what_they_do() {
    for scale in [1.0, 2.0] {
        let rig = Rig::new(Scheme::PreferDark, scale);
        let buttons = rig.bar.buttons();
        assert_eq!(buttons.len(), 3);
        let side = Dim::WindowControl.px_in(SizeClass::Regular);
        for button in &buttons {
            assert_eq!(
                (button.rect[2], button.rect[3]),
                (side, side),
                "{button:?}: logical pixels at {scale}x"
            );
            assert!(
                !button.label.is_empty(),
                "{button:?} has an accessible label"
            );
            assert!(
                (button.rect[1] + side / 2.0 - Dim::TitleBar.px_in(SizeClass::Regular) / 2.0).abs()
                    <= 0.5,
                "centred on the header"
            );
        }
        let close = &buttons[2];
        assert_eq!(
            close.rect[0] + side,
            WIDTH as f32 - 8.0,
            "the close button ends 8 px from the right edge"
        );
        assert!(buttons[0].rect[0] < buttons[1].rect[0] && buttons[1].rect[0] < close.rect[0]);
    }
}

#[test]
fn what_a_click_on_the_bar_means_reaches_the_sink_as_the_trees_requests() {
    let mut rig = Rig::new(Scheme::PreferDark, 1.0);
    let (x, y) = (120.0, 24.0);
    assert_eq!(rig.click(x, y, Button::Left), vec![WindowRequest::DragMove]);
    assert_eq!(
        rig.click(x + 1.0, y, Button::Left),
        vec![WindowRequest::Titlebar {
            click: TitlebarClick::Double,
            at: (x as f32 + 1.0, y as f32)
        }]
    );
    assert_eq!(
        rig.click(x, y, Button::Middle),
        vec![WindowRequest::Titlebar {
            click: TitlebarClick::Middle,
            at: (x as f32, y as f32)
        }],
        "the middle button reaches the root"
    );
    assert_eq!(
        rig.click(x, y, Button::Right),
        vec![WindowRequest::Titlebar {
            click: TitlebarClick::Right,
            at: (x as f32, y as f32)
        }],
        "and so does the secondary one"
    );
    let heard = rig.sink.heard.borrow().clone();
    assert_eq!(
        heard.first().map(String::as_str),
        Some("move"),
        "the sink hears the compositor's events before the root: {heard:?}"
    );
    assert!(
        heard.iter().any(|line| line == "Left down") && heard.iter().any(|line| line == "Left up")
    );
}

#[test]
fn a_press_on_a_window_button_is_the_buttons_and_acts_on_release() {
    let mut rig = Rig::new(Scheme::PreferDark, 1.0);
    for (at, want) in [
        (0, WindowRequest::Minimize),
        (1, WindowRequest::ToggleMaximize),
        (2, WindowRequest::Close),
    ] {
        let (x, y) = rig.button_centre(at);
        assert_eq!(rig.click(x, y, Button::Left), vec![want], "button {at}");
    }
    // A press that goes down on a button and comes up away from it is nothing.
    let (x, y) = rig.button_centre(2);
    rig.content.input(&Input::PointerMove { x, y });
    rig.content.tick(Instant::now());
    rig.pointer(x, y, Button::Left, true);
    rig.content.input(&Input::PointerMove { x: x - 200.0, y });
    rig.pointer(x - 200.0, y, Button::Left, false);
    rig.content.tick(Instant::now());
    assert!(
        rig.sink.requests.borrow().is_empty(),
        "a release off the button closes nothing"
    );
}

#[test]
fn hovering_and_holding_a_button_draw_and_leaving_draws_it_back() {
    for scale in [1.0, 2.0] {
        let mut rig = Rig::new(Scheme::PreferDark, scale);
        let rest = rig.shown();
        let (x, y) = rig.button_centre(2);
        rig.content.input(&Input::PointerEnter { x, y });
        rig.content.input(&Input::PointerMove { x, y });
        rig.settle();
        let over = rig.shown();
        assert_ne!(
            over, rest,
            "the pointer over close draws its fill at {scale}x"
        );
        rig.pointer(x, y, Button::Left, true);
        rig.settle();
        let held = rig.shown();
        assert_ne!(held, over, "holding it draws another at {scale}x");
        rig.pointer(x, y, Button::Left, false);
        rig.content.input(&Input::PointerLeave);
        rig.settle();
        assert_same_pixels(
            &rig.shown(),
            &rest,
            (WIDTH * scale) as usize,
            &format!("the pointer gone, it is as it was at {scale}x"),
        );
    }
}

#[test]
fn a_scale_change_draws_the_bar_again_at_the_new_scale() {
    let mut rig = Rig::new(Scheme::PreferLight, 1.0);
    let chrome = f64::from(rig.bar.chrome());
    rig.content.resize(WIDTH, chrome, 2.0, &Caps::default());
    rig.frame = Frame::new((WIDTH * 2.0) as u32, (chrome * 2.0).round() as u32);
    rig.settle();
    assert_same_pixels(
        &rig.shown(),
        &app_header(Scheme::PreferLight, 2.0, rig.bar.chrome(), true),
        (WIDTH * 2.0) as usize,
        "a scale change draws the bar as an app's header at the new scale",
    );
}

// ---- the history -----------------------------------------------------------------------------------------------------------

fn seen(width: f64, minimised: bool) -> Seen {
    Seen {
        width,
        height: 320.0,
        maximised: false,
        minimised,
    }
}

#[test]
fn the_history_lists_each_state_once_in_the_order_it_was_seen() {
    let mut history = History::default();
    history.note(10, seen(500.0, false));
    history.note(20, seen(500.0, false));
    history.note(30, seen(640.0, false));
    history.note(40, seen(640.0, true));
    history.note(50, seen(500.0, true));
    let states: Vec<_> = history
        .states()
        .map(|(at, state)| (*at, state.width, state.minimised))
        .collect();
    assert_eq!(
        states,
        [
            (10, 500.0, false),
            (30, 640.0, false),
            (40, 640.0, true),
            (50, 500.0, true)
        ],
        "an equal state is not a new one, and a state's time is when it was first seen"
    );
}

#[test]
fn the_history_keeps_the_latest_states_and_drops_the_oldest() {
    let mut history = History::default();
    for step in 0..MOST + 10 {
        history.note(step as u64, seen(step as f64, false));
    }
    let widths: Vec<f64> = history.states().map(|(_, state)| state.width).collect();
    assert_eq!(widths.len(), MOST);
    assert_eq!(widths.first(), Some(&10.0), "the ten oldest went");
    assert_eq!(widths.last(), Some(&(MOST as f64 + 9.0)));
}
