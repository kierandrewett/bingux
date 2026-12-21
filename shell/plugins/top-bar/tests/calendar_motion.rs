//! The calendar's month slide, drawn by the embed host frame by frame: when the month changes the old grid leaves sideways
//! and dims while the new one arrives from the same side over 240 ms (`CalendarPopup.qml`: `monthMotion`, `calendarPageMotion`).
//! The frames are taken with the root's own clock, so what is checked is the plugin's animation and not a compositor's pace.

use std::rc::Rc;
use std::time::{Duration, Instant};

use bingux_shell_top_bar::calendar_state::{Source, View};
use bingux_shell_top_bar::config::Config;
use bingux_shell_top_bar::model::Model;
use bingux_shell_top_bar::ui::{
    Actions, CalendarCommand, Ctx, MetricsCommand, ServicesCommand, Slot, Tip, TrayClick,
};
use bingux_ui::desktop::{AnchorRect, desktop_scope};
use bingux_ui::embed::view::WritableUtils;
use bingux_ui::embed::{Appearance, EmbedRoot};

struct Silent;

impl Actions for Silent {
    fn toggle_search(&self) {}
    fn press(&self, _: Slot) {}
    fn metrics_page(&self, _: bool) {}
    fn area(&self, _: Slot, _: AnchorRect) {}
    fn hover(&self, _: Slot, _: bool) {}
    fn row_tip(&self, _: Option<(String, AnchorRect, Tip)>) {}
    fn tray_click(&self, _: &str, _: TrayClick) {}
    fn tray_menu_event(&self, _: &str, _: i32, _: bingux_sni::MenuEvent) {}
    fn select_keyboard(&self, _: usize) {}
    fn tray_scroll(&self, _: &str, _: f64) {}
    fn volume(&self, _: f64) {}
    fn metrics(&self, _: MetricsCommand) {}
    fn services(&self, _: ServicesCommand) {}
    fn calendar(&self, _: CalendarCommand) {}
    fn stop_sharing(&self) {}
    fn stop_capture(&self, _: Option<i64>) {}
}

/// The grid's rows of the popup (the month card's weekday names and six rows of days sit below the headings).
const GRID: std::ops::Range<usize> = 150..420;

struct Calendar {
    root: EmbedRoot,
    model: Model,
    pixels: Vec<u8>,
}

impl Calendar {
    fn new() -> Self {
        let config = Config::default();
        let model = Model::new(&config);
        let mut calendar = model.calendar;
        calendar.set(View::opened(1_766_300_000_000, Source::default()));
        let ctx = Ctx::new(model, Rc::new(Silent), config);
        let (width, height) = bingux_shell_top_bar::ui::calendar::size(&model.calendar.peek());
        let mut root = EmbedRoot::new(
            move || {
                let ctx = ctx.clone();
                desktop_scope(bingux_shell_top_bar::popups::card(
                    bingux_shell_top_bar::ui::calendar::padded(
                        bingux_shell_top_bar::ui::calendar::Calendar { ctx },
                    ),
                ))
            },
            (width as f32, height as f32),
            1.0,
            Appearance::default(),
        );
        root.set_clear_color([0, 0, 0, 255]);
        let mut shown = Self {
            root,
            model,
            pixels: Vec::new(),
        };
        shown.pixels.resize(shown.root.pixel_buffer_len(), 0);
        shown.settle();
        shown
    }

    /// Draws until nothing changes for a while.
    fn settle(&mut self) {
        let mut quiet = 0;
        for _ in 0..200 {
            self.root.tick(Instant::now());
            if self.root.render(&mut self.pixels).is_empty() {
                quiet += 1;
                if quiet == 8 {
                    return;
                }
            } else {
                quiet = 0;
            }
            std::thread::sleep(Duration::from_millis(16));
        }
    }

    /// The grid's pixels as the last frame drew them.
    fn grid(&self) -> Vec<u8> {
        let (width, _) = self.root.pixel_size();
        let row = width as usize * 4;
        self.pixels[GRID.start * row..GRID.end * row].to_vec()
    }
}

/// How many pixels of two frames of the grid differ by more than 8 in a channel, as a fraction of the grid.
fn changed(a: &[u8], b: &[u8]) -> f64 {
    let pixels = a.len() / 4;
    let differing = a
        .as_chunks::<4>()
        .0
        .iter()
        .zip(b.as_chunks::<4>().0)
        .filter(|(a, b)| {
            a.iter()
                .zip(b.iter())
                .take(3)
                .any(|(a, b)| a.abs_diff(*b) > 8)
        })
        .count();
    differing as f64 / pixels as f64
}

#[test]
fn the_grid_slides_to_the_next_month_and_is_drawn_part_way_on_the_way() {
    let mut calendar = Calendar::new();
    let before = calendar.grid();
    let mut view = calendar.model.calendar;
    view.write().shift_month(1);
    let started = Instant::now();
    let mut frames = Vec::new();
    while started.elapsed() < Duration::from_millis(600) {
        calendar.root.tick(Instant::now());
        calendar.root.render(&mut calendar.pixels);
        frames.push((started.elapsed().as_millis(), calendar.grid()));
        std::thread::sleep(Duration::from_millis(12));
    }
    calendar.settle();
    let after = calendar.grid();
    let month = changed(&before, &after);
    assert!(month > 0.03, "the month changed ({month:.4} of the grid)");
    // Measured at 1x on the box (release build): the settled month differs from the one before in 0.044 of the grid's pixels,
    // and the frames between 56 and 240 ms differ from both in 0.04 to 0.08; the grid has landed 280 ms in. A frame counts as
    // part way when it differs from both months in at least 0.03, two thirds of what the months differ by.
    let report: String = frames
        .iter()
        .map(|(at, frame)| {
            format!(
                "{at} ms: {:.4} from the start, {:.4} from the end\n",
                changed(&before, frame),
                changed(&after, frame)
            )
        })
        .collect();
    let part_way = frames
        .iter()
        .filter(|(_, frame)| changed(&before, frame) > 0.03 && changed(&after, frame) > 0.03)
        .count();
    assert!(
        part_way >= 5,
        "frames drawn part way through the slide:\n{report}"
    );
    let (landed, last) = frames.last().expect("frames");
    assert_eq!(
        changed(&after, last),
        0.0,
        "the grid has landed {landed} ms in:\n{report}"
    );
}
