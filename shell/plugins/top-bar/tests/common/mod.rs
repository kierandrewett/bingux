//! What the calendar's component tests share: the popup drawn into pixels by an embed root, with actions that do nothing.
#![allow(dead_code)]

use std::rc::Rc;
use std::time::{Duration, Instant};

use bingux_shell_panes::calendar_state::{Source, View};
use bingux_shell_panes::ui::{
    Actions as PaneActions, CalendarCommand, MetricsCommand, ServicesCommand, Tip,
};
use bingux_shell_top_bar::config::Config;
use bingux_shell_top_bar::model::Model;
use bingux_shell_top_bar::ui::{Actions, Ctx, Slot, TrayClick};
use bingux_ui::desktop::{AnchorRect, desktop_scope};
use bingux_ui::embed::view::WritableUtils;
use bingux_ui::embed::{Appearance, EmbedRoot, Scheme};

struct Silent;

impl Actions for Silent {
    fn toggle_search(&self) {}
    fn press(&self, _: Slot) {}
    fn metrics_page(&self, _: bool) {}
    fn area(&self, _: Slot, _: AnchorRect) {}
    fn hover(&self, _: Slot, _: bool) {}
    fn tray_click(&self, _: &str, _: TrayClick) {}
    fn tray_menu_event(&self, _: &str, _: i32, _: bingux_sni::MenuEvent) {}
    fn select_keyboard(&self, _: usize) {}
    fn tray_scroll(&self, _: &str, _: f64) {}
    fn volume(&self, _: f64) {}
    fn stop_sharing(&self) {}
    fn stop_capture(&self, _: Option<i64>) {}
}

impl PaneActions for Silent {
    fn row_tip(&self, _: Option<(String, AnchorRect, Tip)>) {}
    fn metrics(&self, _: MetricsCommand) {}
    fn services(&self, _: ServicesCommand) {}
    fn calendar(&self, _: CalendarCommand) {}
}

/// The calendar popup on December 21, 2025, with the event source in the state `source`, drawn at 1x on a black ground.
pub struct Calendar {
    pub root: EmbedRoot,
    pub model: Model,
    pub pixels: Vec<u8>,
}

impl Calendar {
    pub fn new() -> Self {
        Self::with(Source::default(), Scheme::PreferDark)
    }

    pub fn with(source: Source, scheme: Scheme) -> Self {
        let config = Config::default();
        let model = Model::new(&config);
        let mut calendar = model.calendar;
        calendar.set(View::opened(1_766_300_000_000, source));
        let ctx = Ctx::new(model, Rc::new(Silent), config);
        let (width, height) = bingux_shell_panes::ui::calendar::size(&model.calendar.peek());
        let mut root = EmbedRoot::new(
            move || {
                let ctx = ctx.clone();
                desktop_scope(bingux_shell_top_bar::popups::card(
                    bingux_shell_panes::ui::calendar::padded(
                        bingux_shell_panes::ui::calendar::Calendar {
                            ctx: ctx.panes().clone(),
                        },
                    ),
                ))
            },
            (width as f32, height as f32),
            1.0,
            Appearance {
                scheme,
                ..Appearance::default()
            },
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
    pub fn settle(&mut self) {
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

    /// The size of the picture in pixels.
    pub fn size(&self) -> (usize, usize) {
        let (width, height) = self.root.pixel_size();
        (width as usize, height as usize)
    }

    /// The picture as `name.ppm` in the directory `BINGUX_SHOTS` names, for looking at; nothing when it is not set.
    pub fn save(&self, name: &str) {
        let Some(directory) = std::env::var_os("BINGUX_SHOTS") else {
            return;
        };
        let (width, height) = self.size();
        let mut ppm = format!("P6\n{width} {height}\n255\n").into_bytes();
        for pixel in self.pixels.as_chunks::<4>().0 {
            ppm.extend_from_slice(&pixel[..3]);
        }
        let directory = std::path::PathBuf::from(directory);
        let _ = std::fs::create_dir_all(&directory);
        let _ = std::fs::write(directory.join(format!("{name}.ppm")), ppm);
    }
}

/// What the frames of a root cost the thread that makes them, in microseconds of its CPU time (not wall time: a loaded machine
/// does not move it): the turn that runs the tree (`tick`) and the paint (`render`) of a frame that had something to show.
#[derive(Default)]
pub struct Costs {
    tick: Vec<u64>,
    paint: Vec<u64>,
    /// The part of a painted frame that decides what to paint (recording the tree and comparing it with the last frame's record).
    plan: Vec<u64>,
}

impl Costs {
    /// One turn and one frame of `root`, timed. Whether the frame had something to show.
    pub fn frame(&mut self, root: &mut EmbedRoot, pixels: &mut [u8]) -> bool {
        bingux_ui::embed::time_frame_stages();
        let began = bingux_shell_host::timing::thread_cpu();
        root.tick(Instant::now());
        let ticked = bingux_shell_host::timing::thread_cpu();
        let shown = !root.render(pixels).is_empty();
        let painted = bingux_shell_host::timing::thread_cpu();
        self.tick.push((ticked - began).as_micros() as u64);
        for ms in bingux_ui::embed::take_frame_stages().plan_ms {
            self.plan.push((ms * 1000.0) as u64);
        }
        if shown {
            self.paint.push((painted - ticked).as_micros() as u64);
        }
        shown
    }

    /// One line: how many frames, and the median, mean and worst of each cost.
    pub fn report(&mut self, what: &str) {
        fn spread(values: &mut [u64]) -> String {
            values.sort_unstable();
            let mean = values.iter().sum::<u64>() / values.len().max(1) as u64;
            format!(
                "median={} mean={mean} max={}",
                values.get(values.len() / 2).copied().unwrap_or(0),
                values.last().copied().unwrap_or(0)
            )
        }
        eprintln!(
            "PAINTCOST {what}: painted_frames={} paint_us[{}] plan_us[{}] turns={} tick_us[{}]",
            self.paint.len(),
            spread(&mut self.paint),
            spread(&mut self.plan),
            self.tick.len(),
            spread(&mut self.tick),
        );
        self.tick.clear();
        self.paint.clear();
        self.plan.clear();
    }
}
