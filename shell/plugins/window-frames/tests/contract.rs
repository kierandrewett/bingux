//! Contract tests of the window-frames plugin: what its frames ask of the compositor's tree, and the pictures it draws, with no
//! compositor in the way.
//!
//! The plugin's choices live in [`model`], [`gesture`] and [`painter`], which touch no tree, so these tests run them as the plugin
//! does: a window's facts change, the model says which properties to write and which pictures to show, and the real painter draws
//! them with bingux-ui. They assert what pixels in a session cannot show: that a resize writes places and no picture, that focus,
//! hover and scale repaint only what they change, that a hundred windows with one title draw it once, that the handles reach where
//! Gnoblin's contract says, and that the pieces put together are the frame bar of bingux-ui. The session tests
//! (`tests/desktop/session/test_window_frames.py`) load the library into a real compositor.

use std::collections::HashSet;
use std::rc::Rc;

use bingux_shell_host::timing::thread_cpu;
use bingux_shell_window_frames::model::{
    Facts, FrameModel, Handle, Part, Pointer, Prop, Update, Want, Write,
};
use bingux_shell_window_frames::painter::{Painter, Picture};
use bingux_ui::embed::view::IntoElement;
use bingux_ui::embed::{Appearance, EmbedRoot, Scheme};
use bingux_ui::shell::{FrameBar, FrameButton, FrameMetrics, FramePart};

fn appearance(scheme: Scheme) -> Appearance {
    Appearance {
        accent: "blue".to_owned(),
        scheme,
        reduced_motion: true,
        corner_radius: 12.0,
    }
}

fn facts(title: &str, width: f64, height: f64) -> Facts {
    Facts {
        title: title.to_owned(),
        width,
        height,
        focused: true,
        maximised: false,
        fullscreen: false,
        tiled: false,
        scale: 1.0,
        reach: 20.0,
    }
}

fn measure(metrics: &FrameMetrics) -> impl Fn(&str) -> f32 + '_ {
    move |title| metrics.title_width(title)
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

/// Puts what an update names on the painter, as the plugin does, and counts the pictures it had to draw.
fn show(painter: &mut Painter, update: &Update) -> usize {
    let before = painter.stats().painted;
    for (_, Want { part, size, scale }) in &update.pictures {
        painter.picture(part, *size, *scale);
    }
    painter.stats().painted - before
}

#[test]
fn a_new_frame_writes_its_places_its_label_and_every_picture_once() {
    let metrics = FrameMetrics::desktop();
    let mut model = FrameModel::new();
    let update = model.update(&facts("foot", 600.0, 400.0), &metrics, measure(&metrics));
    assert_eq!(
        update.inset,
        Some(49.0),
        "the bar and its hairline are the room the layout leaves above the window"
    );
    assert_eq!(num(&update, Part::Bar, "y"), Some(-49.0));
    assert_eq!(num(&update, Part::Bar, "height"), Some(49.0));
    assert_eq!(num(&update, Part::Bar, "width"), Some(600.0));
    assert!(
        writes_of(&update, Part::Bar).contains(&("placement", Prop::Text("frame".to_owned()))),
        "the bar is a frame node"
    );
    assert!(
        writes_of(&update, Part::Bar).contains(&("label", Prop::Text("foot".to_owned()))),
        "its label is the title"
    );
    assert_eq!(
        update.pictures.len(),
        5,
        "the fill, the title and three buttons"
    );
    let parts: HashSet<Part> = update.pictures.iter().map(|(part, _)| *part).collect();
    assert_eq!(
        parts,
        HashSet::from([
            Part::Bar,
            Part::Title,
            Part::Button(0),
            Part::Button(1),
            Part::Button(2)
        ])
    );
    for (at, name) in [
        "window-minimize-symbolic",
        "window-maximize-symbolic",
        "window-close-symbolic",
    ]
    .into_iter()
    .enumerate()
    {
        assert!(
            writes_of(&update, Part::Button(at)).contains(&("label", Prop::Text(name.to_owned()))),
            "button {at} is labelled with its glyph's icon name {name}"
        );
    }
    let again = model.update(&facts("foot", 600.0, 400.0), &metrics, measure(&metrics));
    assert_eq!(
        again,
        Update::default(),
        "nothing changed, nothing is written"
    );
}

#[test]
fn the_title_is_centred_and_the_buttons_keep_the_right_inset() {
    let metrics = FrameMetrics::desktop();
    let mut model = FrameModel::new();
    let update = model.update(&facts("foot", 600.0, 400.0), &metrics, measure(&metrics));
    let (x, width) = (
        num(&update, Part::Title, "x").unwrap(),
        num(&update, Part::Title, "width").unwrap(),
    );
    assert_eq!(x + width / 2.0, 300.0);
    assert_eq!(num(&update, Part::Title, "height"), Some(48.0));
    let close = num(&update, Part::Button(2), "x").unwrap();
    assert_eq!(
        close + 28.0,
        600.0 - 8.0,
        "the close circle ends 8 px from the edge, as on a header"
    );
    assert_eq!(num(&update, Part::Button(2), "y"), Some(8.0));
    assert_eq!(num(&update, Part::Button(2), "width"), Some(32.0));
}

#[test]
fn a_resize_moves_the_parts_and_paints_nothing() {
    let metrics = FrameMetrics::desktop();
    let mut model = FrameModel::new();
    let mut painter = Painter::new(appearance(Scheme::PreferDark));
    let first = model.update(&facts("foot", 600.0, 400.0), &metrics, measure(&metrics));
    show(&mut painter, &first);
    let painted = painter.stats().painted;
    // A drag of a corner across 400 px of width in 5 px steps and back, the height changing too: two updates for each size, as a
    // corner drag changes `width` and `height` one after the other.
    let mut pictures = 0;
    let mut writes = 0;
    let sizes: Vec<(f64, f64)> = (0..=80)
        .map(|step| (600.0 + 5.0 * f64::from(step), 400.0 + 2.0 * f64::from(step)))
        .collect();
    for (width, height) in sizes.iter().chain(sizes.iter().rev()) {
        let update = model.update(&facts("foot", *width, 400.0), &metrics, measure(&metrics));
        pictures += update.pictures.len();
        writes += update.writes.len();
        let update = model.update(&facts("foot", *width, *height), &metrics, measure(&metrics));
        pictures += update.pictures.len();
        writes += update.writes.len();
        assert_eq!(
            update.inset, None,
            "a resize never changes the room the bar takes"
        );
    }
    assert_eq!(
        pictures, 0,
        "no picture is put on a node while the size changes"
    );
    assert_eq!(painter.stats().painted, painted, "and none is drawn");
    assert!(writes > 0, "only places are written");
    // What a width change writes: the bar's width, the title's x, the three buttons' x and the handles' places.
    let mut after = FrameModel::new();
    after.update(&facts("foot", 600.0, 400.0), &metrics, measure(&metrics));
    let update = after.update(&facts("foot", 640.0, 400.0), &metrics, measure(&metrics));
    let parts: HashSet<Part> = update.writes.iter().map(|write| write.part).collect();
    assert!(
        parts.contains(&Part::Bar)
            && parts.contains(&Part::Title)
            && parts.contains(&Part::Button(0))
    );
    assert!(
        update
            .writes
            .iter()
            .all(|write| matches!(write.key, "x" | "y" | "width" | "height")),
        "places only: {:?}",
        update.writes
    );
}

#[test]
fn a_title_wider_than_its_room_is_drawn_once_for_each_width_it_shows() {
    let metrics = FrameMetrics::desktop();
    let title = "A title that is much too long to fit between the buttons of a narrow window";
    let mut model = FrameModel::new();
    let mut painter = Painter::new(appearance(Scheme::PreferDark));
    let mut shown: Vec<u32> = Vec::new();
    for width in (300..=700).step_by(10) {
        let update = model.update(
            &facts(title, f64::from(width), 300.0),
            &metrics,
            measure(&metrics),
        );
        for (part, want) in &update.pictures {
            if *part == Part::Title {
                shown.push(want.size.0 as u32);
            }
        }
        show(&mut painter, &update);
    }
    let distinct: HashSet<u32> = shown.iter().copied().collect();
    assert_eq!(
        shown.len(),
        distinct.len(),
        "each width is drawn once: {shown:?}"
    );
    // A bar wide enough for the whole title draws it once at its own width, and wider bars draw nothing more.
    model.update(&facts(title, 1500.0, 300.0), &metrics, measure(&metrics));
    let again = model.update(&facts(title, 1520.0, 300.0), &metrics, measure(&metrics));
    assert!(
        again.pictures.is_empty(),
        "widths at which the whole title ({} px) fits draw nothing",
        metrics.title_width(title).ceil()
    );
}

#[test]
fn focus_scale_hover_and_the_title_each_paint_only_what_they_change() {
    let metrics = FrameMetrics::desktop();
    let mut model = FrameModel::new();
    model.update(&facts("foot", 600.0, 400.0), &metrics, measure(&metrics));

    let mut unfocused = facts("foot", 600.0, 400.0);
    unfocused.focused = false;
    let update = model.update(&unfocused, &metrics, measure(&metrics));
    let parts: HashSet<Part> = update.pictures.iter().map(|(part, _)| *part).collect();
    assert_eq!(
        parts,
        HashSet::from([
            Part::Title,
            Part::Button(0),
            Part::Button(1),
            Part::Button(2)
        ]),
        "losing the keyboard draws the title and the glyphs in the muted ink, and not the fill"
    );

    assert!(model.set_pointer(Pointer::Over(FrameButton::Close)));
    let update = model.update(&unfocused, &metrics, measure(&metrics));
    assert_eq!(update.pictures.len(), 1, "a hover draws its button");
    assert_eq!(update.pictures[0].0, Part::Button(2));
    assert!(
        writes_of(&update, Part::Button(2))
            .contains(&("tags", Prop::Texts(vec!["hover".to_owned()]))),
        "the hover is state a test can read"
    );
    assert!(
        !model.set_pointer(Pointer::Over(FrameButton::Close)),
        "the same pointer changes nothing"
    );
    assert!(model.set_pointer(Pointer::Held(FrameButton::Close)));
    let update = model.update(&unfocused, &metrics, measure(&metrics));
    assert!(writes_of(&update, Part::Button(2)).contains(&(
        "tags",
        Prop::Texts(vec!["hover".to_owned(), "pressed".to_owned()])
    )));
    model.set_pointer(Pointer::Away);
    let update = model.update(&unfocused, &metrics, measure(&metrics));
    assert!(writes_of(&update, Part::Button(2)).contains(&("tags", Prop::Texts(Vec::new()))));

    let mut renamed = unfocused.clone();
    renamed.title = "foot - ~/dev".to_owned();
    let update = model.update(&renamed, &metrics, measure(&metrics));
    let parts: Vec<Part> = update.pictures.iter().map(|(part, _)| *part).collect();
    assert_eq!(parts, [Part::Title], "a new title draws the title");
    assert!(
        writes_of(&update, Part::Bar).contains(&("label", Prop::Text("foot - ~/dev".to_owned())))
    );

    let mut sharp = renamed.clone();
    sharp.scale = 2.0;
    let update = model.update(&sharp, &metrics, measure(&metrics));
    assert_eq!(
        update.pictures.len(),
        5,
        "a new scale draws every part again, at that scale"
    );
    assert!(update.pictures.iter().all(|(_, want)| want.scale == 2.0));
}

#[test]
fn a_maximised_window_shows_the_restore_button_and_no_handles_and_a_fullscreen_one_no_bar() {
    let metrics = FrameMetrics::desktop();
    let mut model = FrameModel::new();
    let normal = model.update(&facts("foot", 600.0, 400.0), &metrics, measure(&metrics));
    assert!(Handle::ALL.iter().enumerate().all(|(at, _)| {
        writes_of(&normal, Part::Handle(at)).contains(&("visible", Prop::Bool(true)))
    }));

    let mut maximised = facts("foot", 1920.0, 1031.0);
    maximised.maximised = true;
    let update = model.update(&maximised, &metrics, measure(&metrics));
    assert!(
        Handle::ALL
            .iter()
            .enumerate()
            .all(|(at, _)| writes_of(&update, Part::Handle(at))
                .contains(&("visible", Prop::Bool(false)))),
        "a maximised window is not resized from its edges"
    );
    assert!(
        writes_of(&update, Part::Button(1))
            .contains(&("label", Prop::Text("window-restore-symbolic".to_owned())))
    );
    assert_eq!(
        update.pictures.len(),
        1,
        "only the maximise button is drawn again"
    );
    assert_eq!(update.pictures[0].0, Part::Button(1));
    assert_eq!(update.inset, None, "a maximised window still has its bar");

    let mut tiled = facts("foot", 960.0, 1031.0);
    tiled.tiled = true;
    let update = model.update(&tiled, &metrics, measure(&metrics));
    assert!(
        Handle::ALL
            .iter()
            .enumerate()
            .all(|(at, _)| writes_of(&update, Part::Handle(at))
                .iter()
                .all(|(key, _)| *key != "visible")),
        "a window that goes from maximised to tiled keeps its handles hidden and writes nothing about them"
    );
    assert!(
        writes_of(&update, Part::Button(1))
            .contains(&("label", Prop::Text("window-maximize-symbolic".to_owned())))
    );
    let mut floating = FrameModel::new();
    floating.update(&facts("foot", 600.0, 400.0), &metrics, measure(&metrics));
    let update = floating.update(&tiled, &metrics, measure(&metrics));
    assert!(
        writes_of(&update, Part::Handle(0)).contains(&("visible", Prop::Bool(false))),
        "a tiled window has no handles either"
    );

    let mut fullscreen = facts("foot", 1920.0, 1080.0);
    fullscreen.fullscreen = true;
    let update = model.update(&fullscreen, &metrics, measure(&metrics));
    assert!(
        writes_of(&update, Part::Bar).contains(&("visible", Prop::Bool(false))),
        "no bar on a fullscreen window"
    );
    assert_eq!(update.inset, Some(0.0), "and no room for one");
}

#[test]
fn the_handles_reach_outside_the_window_and_resize_reach_moves_them() {
    let metrics = FrameMetrics::desktop();
    let mut model = FrameModel::new();
    let update = model.update(&facts("foot", 400.0, 300.0), &metrics, measure(&metrics));
    let rect = |at: usize, update: &Update| -> [f64; 4] {
        ["x", "y", "width", "height"]
            .map(|key| num(update, Part::Handle(at), key).expect("a place"))
    };
    let top = -49.0;
    let reach = 20.0;
    for (at, handle) in Handle::ALL.into_iter().enumerate() {
        assert_eq!(
            rect(at, &update),
            handle.rect(400.0, 300.0, top, reach),
            "{handle:?}"
        );
    }
    // The right handle starts at the window's right edge and covers the content and the bar; the top one lies over the bar.
    assert_eq!(rect(3, &update), [400.0, -49.0, 20.0, 349.0]);
    assert_eq!(rect(0, &update), [0.0, -69.0, 400.0, 20.0]);
    assert_eq!(rect(7, &update), [400.0, 300.0, 20.0, 20.0]);
    let mut closer = facts("foot", 400.0, 300.0);
    closer.reach = 6.0;
    let before = rect(3, &update);
    let update = model.update(&closer, &metrics, measure(&metrics));
    assert!(
        update.pictures.is_empty(),
        "a new reach moves handles and draws nothing"
    );
    assert!(
        update
            .writes
            .iter()
            .all(|write| matches!(write.part, Part::Handle(_))),
        "and moves nothing else"
    );
    // Only what changed is written: the right handle's width, and not its x, y or height.
    let right = ["x", "y", "width", "height"].map(|key| num(&update, Part::Handle(3), key));
    assert_eq!(right, [None, None, Some(6.0), None]);
    let now: Vec<f64> = right
        .iter()
        .zip(before)
        .map(|(written, was)| written.unwrap_or(was))
        .collect();
    assert_eq!(now, [400.0, -49.0, 6.0, 349.0]);
    assert_eq!(Handle::Right.rect(400.0, 300.0, top, 6.0).to_vec(), now);
    assert_eq!(Handle::Left.cursor(), "w-resize");
    assert_eq!(Handle::BottomRight.cursor(), "se-resize");
}

/// One window each in the dark and the light scheme, at 1x and 2x, drawn by the painter.
fn pictures_at(
    scheme: Scheme,
    scale: f64,
) -> (Vec<(Part, Want, std::rc::Rc<Picture>)>, FrameMetrics) {
    let metrics = FrameMetrics::desktop();
    let mut model = FrameModel::new();
    let mut painter = Painter::new(appearance(scheme));
    let mut want = facts("Terminal", 480.0, 300.0);
    want.scale = scale;
    let update = model.update(&want, &metrics, measure(&metrics));
    let drawn = update
        .pictures
        .into_iter()
        .map(|(part, want)| {
            let picture = painter.picture(&want.part, want.size, want.scale);
            (part, want, picture)
        })
        .collect();
    (drawn, metrics)
}

/// `over` composed on `under`: premultiplied RGBA, rows packed.
fn over(
    under: &mut [u8],
    width: usize,
    picture: &Picture,
    left: i64,
    top: i64,
    stretch: Option<usize>,
) {
    let target = stretch.unwrap_or(picture.width as usize);
    for row in 0..picture.height as usize {
        for column in 0..target {
            let source = column * picture.width as usize / target;
            let from = (row * picture.width as usize + source) * 4;
            let (x, y) = (left + column as i64, top + row as i64);
            if x < 0 || y < 0 || x as usize >= width {
                continue;
            }
            let to = (y as usize * width + x as usize) * 4;
            if to + 4 > under.len() {
                continue;
            }
            let alpha = u32::from(picture.rows[from + 3]);
            for channel in 0..4 {
                let low = u32::from(under[to + channel]) * (255 - alpha) / 255;
                under[to + channel] =
                    (u32::from(picture.rows[from + channel]) + low).min(255) as u8;
            }
        }
    }
}

#[test]
fn the_parts_laid_over_each_other_are_the_frame_bar_in_both_schemes_at_1x_and_2x() {
    for scheme in [Scheme::PreferDark, Scheme::PreferLight] {
        for scale in [1.0, 2.0] {
            let (drawn, metrics) = pictures_at(scheme, scale);
            let layout = metrics.layout(480.0, metrics.title_width("Terminal"));
            let px = |logical: f32| (f64::from(logical) * scale).round() as i64;
            let (width, height) = (px(480.0) as usize, px(metrics.height()) as usize);
            let mut canvas = vec![0u8; width * height * 4];
            for (part, want, picture) in &drawn {
                match part {
                    Part::Bar => over(&mut canvas, width, picture, 0, 0, Some(width)),
                    Part::Title => over(
                        &mut canvas,
                        width,
                        picture,
                        px(layout.title.unwrap().0),
                        0,
                        None,
                    ),
                    Part::Button(at) => over(
                        &mut canvas,
                        width,
                        picture,
                        px(layout.buttons[*at].0),
                        px(layout.buttons[*at].1),
                        None,
                    ),
                    Part::Handle(_) => unreachable!("a handle has no picture: {want:?}"),
                }
            }
            let mut root = EmbedRoot::new(
                || FrameBar::new("Terminal", 480.0).into_element(),
                (480.0, metrics.height()),
                scale,
                appearance(scheme),
            );
            root.set_clear_color([0, 0, 0, 0]);
            root.settle(std::time::Duration::from_millis(400));
            let mut whole = vec![0u8; root.pixel_buffer_len()];
            root.render(&mut whole);
            assert_eq!(whole.len(), canvas.len());
            // Where the pictures and the bar differ, by region: the title, each button, and the rest (the fill and the hairline).
            let region = |x: f32, y: f32, w: f32, h: f32| {
                (
                    px(x) as usize,
                    px(y) as usize,
                    (px(x + w) as usize).min(width),
                    (px(y + h) as usize).min(height),
                )
            };
            let boxes = [
                (
                    "title",
                    layout
                        .title
                        .map_or((0, 0, 0, 0), |(x, w)| region(x, 0.0, w, metrics.bar)),
                ),
                (
                    "minimise",
                    region(
                        layout.buttons[0].0,
                        layout.buttons[0].1,
                        metrics.target,
                        metrics.target,
                    ),
                ),
                (
                    "maximise",
                    region(
                        layout.buttons[1].0,
                        layout.buttons[1].1,
                        metrics.target,
                        metrics.target,
                    ),
                ),
                (
                    "close",
                    region(
                        layout.buttons[2].0,
                        layout.buttons[2].1,
                        metrics.target,
                        metrics.target,
                    ),
                ),
            ];
            let mut report = Vec::new();
            let mut total = 0usize;
            let mut worst_all = 0u8;
            for (name, (left, top, right, bottom)) in
                boxes.into_iter().chain([("rest", (0, 0, 0, 0))])
            {
                let (mut off, mut worst) = (0usize, 0u8);
                for row in 0..height {
                    for column in 0..width {
                        let inside = column >= left && column < right && row >= top && row < bottom;
                        let in_any = boxes.iter().any(|(_, (l, t, r, b))| {
                            column >= *l && column < *r && row >= *t && row < *b
                        });
                        if name == "rest" && in_any || name != "rest" && !inside {
                            continue;
                        }
                        let at = (row * width + column) * 4;
                        for channel in 0..4 {
                            let diff = canvas[at + channel].abs_diff(whole[at + channel]);
                            worst = worst.max(diff);
                            off += usize::from(diff > 6);
                        }
                    }
                }
                total += off;
                worst_all = worst_all.max(worst);
                report.push(format!("{name}: {off} channels over 6, largest {worst}"));
            }
            if let Ok(dir) = std::env::var("BINGUX_FRAME_SHOTS") {
                // Binary PPM: the colour channels of each pixel, which the tester converts to a PNG to look at.
                let save = |name: &str, bytes: &[u8]| {
                    let mut file = format!("P6\n{width} {height}\n255\n").into_bytes();
                    file.extend(
                        bytes
                            .chunks(4)
                            .flat_map(|pixel| [pixel[0], pixel[1], pixel[2]]),
                    );
                    let _ = std::fs::write(format!("{dir}/{name}-{scheme:?}-{scale}x.ppm"), file);
                };
                save("laid", &canvas);
                save("whole", &whole);
            }
            let label = format!("{scheme:?} at {scale}x");
            for (part, _, picture) in &drawn {
                let opaque = picture
                    .rows
                    .chunks(4)
                    .filter(|pixel| pixel[3] == 255)
                    .count();
                report.push(format!(
                    "{part:?}: first pixel {:?}, {opaque} of {} opaque",
                    &picture.rows[..4],
                    picture.rows.len() / 4
                ));
            }
            assert!(
                total * 200 <= canvas.len() / 4,
                "{label}: {total} channels of {} differ by more than 6 (largest difference {worst_all}): the pictures are not the bar ({})",
                canvas.len(),
                report.join("; ")
            );
        }
    }
}

#[test]
fn a_picture_is_as_big_as_its_part_at_the_scale() {
    for scale in [1.0, 2.0] {
        let (drawn, metrics) = pictures_at(Scheme::PreferDark, scale);
        for (part, want, picture) in &drawn {
            let expect = |logical: f32| (f64::from(logical) * scale).round() as u32;
            assert_eq!(picture.width, expect(want.size.0), "{part:?} at {scale}x");
            assert_eq!(picture.height, expect(want.size.1), "{part:?} at {scale}x");
            assert_eq!(
                picture.rows.len(),
                picture.width as usize * picture.height as usize * 4
            );
            assert!(
                picture.rows.iter().any(|byte| *byte != 0),
                "{part:?} at {scale}x draws something"
            );
        }
        let fill = drawn.iter().find(|(part, ..)| *part == Part::Bar).unwrap();
        assert_eq!(
            (fill.2.width, fill.2.height),
            (scale as u32, (f64::from(metrics.height()) * scale) as u32),
            "the fill is one logical pixel wide and the whole bar high"
        );
    }
}

#[test]
fn a_title_and_a_button_are_opaque_in_the_bars_tone_where_they_draw_nothing() {
    // A root draws its window's black backdrop behind whatever it does not cover, so a title or a glyph with no fill of its own would
    // be a black box over the bar. Each is drawn on the bar's tone instead: its picture is opaque and its corner is the fill's pixel.
    let metrics = FrameMetrics::desktop();
    for scheme in [Scheme::PreferDark, Scheme::PreferLight] {
        let mut painter = Painter::new(appearance(scheme));
        let fill = painter.picture(&FramePart::Fill, (1.0, metrics.height()), 1.0);
        assert!(
            fill.rows.chunks(4).all(|pixel| pixel[3] == 255),
            "the fill covers the bar"
        );
        let tone = fill.rows[..4].to_vec();
        let title = painter.picture(
            &FramePart::Title {
                text: "Terminal".to_owned(),
                active: true,
            },
            (60.0, metrics.bar),
            1.0,
        );
        let button = painter.picture(
            &FramePart::Button {
                button: FrameButton::Minimise,
                maximised: false,
                active: true,
                state: bingux_ui::shell::FrameButtonState::Rest,
            },
            (metrics.target, metrics.target),
            1.0,
        );
        for (what, picture) in [("title", &title), ("button", &button)] {
            let same = picture
                .rows
                .chunks(4)
                .filter(|pixel| *pixel == tone.as_slice())
                .count();
            let total = picture.rows.len() / 4;
            assert!(
                picture.rows.chunks(4).all(|pixel| pixel[3] == 255),
                "{what} in {scheme:?}: every pixel is opaque"
            );
            assert_eq!(
                &picture.rows[..4],
                tone.as_slice(),
                "{what} in {scheme:?}: the corner is the bar's tone"
            );
            assert!(
                same * 10 > total * 8,
                "{what} in {scheme:?}: most of the picture is the bar's tone ({same} of {total} pixels)"
            );
        }
    }
}

#[test]
fn every_state_of_every_button_has_its_glyph_in_both_schemes() {
    for scheme in [Scheme::PreferDark, Scheme::PreferLight] {
        let mut painter = Painter::new(appearance(scheme));
        for button in FrameButton::ALL {
            for maximised in [false, true] {
                for active in [true, false] {
                    for state in [
                        bingux_ui::shell::FrameButtonState::Rest,
                        bingux_ui::shell::FrameButtonState::Hovered,
                        bingux_ui::shell::FrameButtonState::Pressed,
                    ] {
                        let part = FramePart::Button {
                            button,
                            maximised,
                            active,
                            state,
                        };
                        let picture = painter.picture(&part, (32.0, 32.0), 1.0);
                        let opaque = picture
                            .rows
                            .chunks(4)
                            .filter(|pixel| pixel[3] > 200)
                            .count();
                        let any = picture.rows.chunks(4).filter(|pixel| pixel[3] > 0).count();
                        assert!(
                            any > 30,
                            "{part:?} in {scheme:?} draws its glyph ({any} pixels)"
                        );
                        if state != bingux_ui::shell::FrameButtonState::Rest {
                            assert!(
                                opaque > 250,
                                "{part:?} in {scheme:?} draws a face under the pointer ({opaque} opaque pixels)"
                            );
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn the_two_schemes_draw_two_looks_and_a_change_of_scheme_draws_again() {
    let part = FramePart::Fill;
    let mut painter = Painter::new(appearance(Scheme::PreferDark));
    let dark = painter.picture(&part, (1.0, 49.0), 1.0);
    let painted = painter.stats().painted;
    assert!(
        Rc::ptr_eq(&dark, &painter.picture(&part, (1.0, 49.0), 1.0)),
        "the same part is the same picture"
    );
    assert_eq!(painter.stats().painted, painted);
    assert!(
        !painter.set_appearance(appearance(Scheme::PreferDark)),
        "the same appearance changes nothing"
    );
    assert!(painter.set_appearance(appearance(Scheme::PreferLight)));
    let light = painter.picture(&part, (1.0, 49.0), 1.0);
    assert_eq!(
        painter.stats().painted,
        painted + 1,
        "a new appearance draws the picture again"
    );
    assert_ne!(dark.rows, light.rows, "light and dark are not one picture");
    // A fill the same on every row but the last two: the chrome tone and the hairline, which differ.
    assert_eq!(light.rows[..4], light.rows[4 * 10..4 * 11]);
    assert_ne!(
        light.rows[..4],
        light.rows[4 * 48..4 * 49],
        "the hairline is not the chrome tone"
    );
}

#[test]
fn twenty_windows_draw_their_shared_parts_once_and_a_title_each() {
    let metrics = FrameMetrics::desktop();
    let mut painter = Painter::new(appearance(Scheme::PreferDark));
    // The root, the fonts and the icons are the plugin's start-up, not a window's.
    painter.warm(&metrics);
    let titles: Vec<String> = (0..20)
        .map(|at| format!("Terminal {at}: ~/dev/project-{at}"))
        .collect();
    let ms = |cpu: std::time::Duration| cpu.as_secs_f64() * 1000.0;
    for scale in [1.0, 2.0] {
        let mut frames: Vec<FrameModel> = (0..20).map(|_| FrameModel::new()).collect();
        let (mut opened, mut slowest) = (0.0, 0.0f64);
        let before = painter.stats();
        for (at, frame) in frames.iter_mut().enumerate() {
            let mut now = facts(&titles[at], 640.0 + at as f64 * 10.0, 400.0);
            now.scale = scale;
            let began = thread_cpu();
            let update = frame.update(&now, &metrics, measure(&metrics));
            show(&mut painter, &update);
            let took = ms(thread_cpu() - began);
            opened += took;
            slowest = slowest.max(took);
        }
        let drawn = painter.stats().painted - before.painted;
        // 20 titles: the fill and the buttons were drawn at both scales when the plugin loaded.
        let expected = 20;
        assert_eq!(
            drawn, expected,
            "{scale}x: twenty windows with twenty titles draw {expected} pictures, not 100"
        );
        // A focus change on every window: 20 titles in the muted ink, and the three glyphs once.
        let (mut refocused, before) = (0.0, painter.stats());
        for (at, frame) in frames.iter_mut().enumerate() {
            let mut now = facts(&titles[at], 640.0 + at as f64 * 10.0, 400.0);
            now.scale = scale;
            now.focused = false;
            let began = thread_cpu();
            let update = frame.update(&now, &metrics, measure(&metrics));
            show(&mut painter, &update);
            refocused += ms(thread_cpu() - began);
        }
        assert_eq!(
            painter.stats().painted - before.painted,
            23,
            "{scale}x: the glyphs are drawn once for twenty windows"
        );
        // A drag-resize of every window by one step each: places only.
        let (mut resized, before) = (0.0, painter.stats());
        for (at, frame) in frames.iter_mut().enumerate() {
            let mut now = facts(&titles[at], 700.0 + at as f64 * 10.0, 420.0);
            now.scale = scale;
            now.focused = false;
            let began = thread_cpu();
            let update = frame.update(&now, &metrics, measure(&metrics));
            show(&mut painter, &update);
            resized += ms(thread_cpu() - began);
        }
        assert_eq!(
            painter.stats().painted,
            before.painted,
            "{scale}x: a resize of twenty windows draws nothing"
        );
        println!(
            "frames {scale}x: 20 windows opened in {opened:.1} ms of cpu (slowest {slowest:.2} ms), refocused in {refocused:.1} ms, resized in {resized:.2} ms"
        );
        assert!(
            slowest < 5.0,
            "{scale}x: the slowest window took {slowest:.2} ms of cpu to open, over the 5 ms a plugin turn has"
        );
    }
    assert!(
        painter.stats().reused > 0,
        "windows share what they show alike"
    );
}
