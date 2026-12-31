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
use bingux_ui::desktop::AnchorRect;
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
    fn select_workspace(&self, _id: &str) {}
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
        Self::build(source, scheme, false, [0, 0, 0, 255], 1.0)
    }

    /// The popup on a black ground at `scale` (a display scaled 2 has four times the pixels to paint).
    pub fn at_scale(scale: f64) -> Self {
        Self::build(
            Source::default(),
            Scheme::PreferDark,
            false,
            [0, 0, 0, 255],
            scale,
        )
    }

    /// The popup as the plugin scopes it ([`bingux_shell_top_bar::popups::scoped`]) for a renderer that cannot blur (`flat`) or
    /// can, drawn on a clear ground, so a pixel's alpha is the card's own.
    pub fn scoped(flat: bool) -> Self {
        Self::build(
            Source::default(),
            Scheme::PreferDark,
            flat,
            [0, 0, 0, 0],
            1.0,
        )
    }

    fn build(source: Source, scheme: Scheme, flat: bool, ground: [u8; 4], scale: f64) -> Self {
        let config = Config::default();
        let model = Model::new(&config);
        let mut calendar = model.calendar;
        calendar.set(View::opened(1_766_300_000_000, source));
        let ctx = Ctx::new(model, Rc::new(Silent), config);
        let (width, height) = bingux_shell_panes::ui::calendar::size(&model.calendar.peek());
        let mut root = EmbedRoot::new(
            move || {
                let ctx = ctx.clone();
                bingux_shell_top_bar::popups::scoped(
                    bingux_shell_top_bar::popups::card(bingux_shell_panes::ui::calendar::padded(
                        bingux_shell_panes::ui::calendar::Calendar {
                            ctx: ctx.panes().clone(),
                        },
                    )),
                    flat,
                )
            },
            (width as f32, height as f32),
            scale,
            Appearance {
                scheme,
                ..Appearance::default()
            },
        );
        root.set_clear_color(ground);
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
