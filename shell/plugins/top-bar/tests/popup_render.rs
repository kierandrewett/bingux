//! Component tests of the metrics popup: the page drawn into pixels by the embed host at 1x and 2x, in the dark and the light
//! scheme, so what each page shows and where is checked without a compositor. With `BINGUX_SHOTS` set to a directory every
//! frame is also written there as a PPM for looking at.
#![allow(clippy::type_complexity)]

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use bingux_shell_panes::model::{Gpu, Hardware, Metrics, Point, Process, Sample, Volume};
use bingux_shell_panes::ui::metrics::{MetricsPopup, Page};
use bingux_shell_panes::ui::{
    Actions as PaneActions, CalendarCommand, MetricsCommand, ServicesCommand, Tip,
};
use bingux_shell_top_bar::config::Config;
use bingux_shell_top_bar::model::Model;
use bingux_shell_top_bar::ui::{Actions, Ctx, Slot, TrayClick};
use bingux_ui::desktop::{AnchorRect, desktop_scope};
use bingux_ui::embed::view::WritableUtils;
use bingux_ui::embed::{Appearance, EmbedRoot, Scheme};

mod common;

#[derive(Default)]
struct Recorded {
    commands: RefCell<Vec<String>>,
}

impl Actions for Recorded {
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

impl PaneActions for Recorded {
    fn row_tip(&self, _: Option<(String, AnchorRect, Tip)>) {}
    fn metrics(&self, command: MetricsCommand) {
        self.commands.borrow_mut().push(format!("{command:?}"));
    }
    fn services(&self, command: ServicesCommand) {
        self.commands.borrow_mut().push(format!("{command:?}"));
    }
    fn calendar(&self, _: CalendarCommand) {}
}

fn metrics() -> Metrics {
    let now = 1_000_000_i64;
    let cores: Vec<(u32, Option<f64>)> =
        (0..8).map(|id| (id, Some(70.0 + f64::from(id)))).collect();
    let history = (0..60)
        .map(|second| Point {
            at: now - (59 - second) * 1000,
            cpu: Some(40.0 + (second as f64 * 0.7).sin() * 30.0),
            memory: Some(5.0 + second as f64 * 0.01),
            memory_used: 800 << 20,
            receive: Some(1000.0 + second as f64 * 100.0),
            send: Some(500.0),
            swap: Some(1.0),
            swap_used: Some(1 << 20),
            swap_total: Some(4 << 30),
            disk_read: Some(2000.0),
            disk_write: Some(900.0),
            cores: cores
                .iter()
                .map(|(id, _)| {
                    (
                        *id,
                        Some(50.0 + (second as f64 * 0.3 + f64::from(*id)).sin() * 40.0),
                    )
                })
                .collect(),
            ..Point::default()
        })
        .collect();
    let processes = (0..40)
        .map(|index| Process {
            pid: 1000 + index,
            name: format!("process-{index}"),
            command: format!("/usr/bin/process-{index}"),
            argv: vec![format!("/usr/bin/process-{index}")],
            cpu: 20.0 - f64::from(index) * 0.4,
            memory: 500.0e6 / f64::from(index + 1),
            start_time: 100 + u64::from(index),
            state: if index % 5 == 0 { "R" } else { "S" }.to_owned(),
            ..Process::default()
        })
        .collect::<Vec<_>>();
    Metrics {
        available: true,
        sample: Some(Sample {
            cpu: Some(100.0),
            memory_total: 16 << 30,
            memory_used: 857 << 20,
            receive: Some(6000.0),
            send: Some(500.0),
            temperature: None,
            load1: Some(54.54),
            load5: Some(50.33),
            load15: Some(52.76),
            logical_cpus: Some(8),
            swap_used: Some(1 << 20),
            swap_total: Some(4 << 30),
            disk_read: Some(2000.0),
            disk_write: Some(900.0),
            cores,
        }),
        hardware: Some(Hardware {
            cpu_model: "Example Processor 3000".to_owned(),
            kernel: "6.8.0-generic".to_owned(),
            cpu_mhz: Some(3200.0),
            uptime_seconds: Some(2.0 * 3600.0 + 24.0 * 60.0),
            process_count: 40,
            gpus: vec![Gpu {
                name: "Virtio GPU".to_owned(),
                driver: "virtio_gpu".to_owned(),
                pci_address: "0000:00:02.0".to_owned(),
                busy_percent: Some(12.0),
                memory_used: Some(100.0e6),
                memory_total: Some(1.0e9),
                ..Gpu::default()
            }],
            storage: vec![
                Volume {
                    path: "/".to_owned(),
                    total: 100.0e9,
                    available: 60.0e9,
                },
                Volume {
                    path: "/home".to_owned(),
                    total: 500.0e9,
                    available: 100.0e9,
                },
            ],
            processes,
            processes_sampled_at: Some(1),
        }),
        history,
        chart_time: now,
    }
}

/// A rig of the model with the readings above and the popup at `size`.
struct Popup {
    root: EmbedRoot,
    pixels: Vec<u8>,
    model: Model,
    #[allow(dead_code)]
    actions: Rc<Recorded>,
}

fn popup(size: (f32, f32), scale: f64, scheme: Scheme) -> Popup {
    let config = Config::default();
    let model = Model::new(&config);
    let mut readings = model.metrics;
    readings.set(metrics());
    let actions = Rc::new(Recorded::default());
    let ctx = Ctx::new(model, actions.clone(), config);
    let appearance = Appearance {
        scheme,
        ..Appearance::default()
    };
    let mut root = EmbedRoot::new(
        move || {
            let ctx = ctx.clone();
            desktop_scope(bingux_shell_top_bar::popups::card(
                bingux_shell_panes::ui::calendar::padded(MetricsPopup {
                    ctx: ctx.panes().clone(),
                }),
            ))
        },
        size,
        scale,
        appearance,
    );
    root.set_clear_color([0, 0, 0, 255]);
    Popup {
        root,
        pixels: Vec::new(),
        model,
        actions,
    }
}

impl Popup {
    fn settle(&mut self) {
        self.pixels.resize(self.root.pixel_buffer_len(), 0);
        let mut quiet = 0;
        for _ in 0..80 {
            self.root.tick(Instant::now());
            if self.root.render(&mut self.pixels).is_empty() {
                quiet += 1;
                if quiet == 4 {
                    return;
                }
            } else {
                quiet = 0;
            }
            std::thread::sleep(Duration::from_millis(16));
        }
    }

    fn show(&mut self, page: Page) {
        let mut view = self.model.metrics_view;
        let mut shown = *view.peek();
        shown.page = page;
        view.set(shown);
        let (width, height) = bingux_shell_panes::ui::metrics::size(shown, 1000.0);
        self.root.resize((width as f32, height as f32));
        self.settle();
    }

    fn save(&self, name: &str) {
        let Ok(dir) = std::env::var("BINGUX_SHOTS") else {
            return;
        };
        let (width, height) = self.root.pixel_size();
        let mut ppm = format!("P6\n{width} {height}\n255\n").into_bytes();
        for pixel in self.pixels.as_chunks::<4>().0 {
            ppm.extend_from_slice(&pixel[..3]);
        }
        std::fs::write(format!("{dir}/{name}.ppm"), ppm).expect("the shot is written");
    }

    /// How many pixels differ from the first pixel of the frame, a measure of whether anything was drawn.
    fn ink(&self, rows: std::ops::Range<u32>) -> usize {
        let (width, _) = self.root.pixel_size();
        let first = &self.pixels[..4];
        self.pixels
            .as_chunks::<4>()
            .0
            .iter()
            .enumerate()
            .filter(|(at, pixel)| rows.contains(&((*at as u32) / width)) && pixel[..] != *first)
            .count()
    }
}

#[test]
fn every_page_of_the_popup_draws_at_each_scale_and_scheme() {
    for (scale, scheme, name) in [
        (1.0, Scheme::PreferDark, "1x-dark"),
        (2.0, Scheme::PreferDark, "2x-dark"),
        (1.0, Scheme::PreferLight, "1x-light"),
    ] {
        let height = if scale > 1.0 { 440.0 } else { 640.0 };
        let mut popup = popup((520.0, height), scale, scheme);
        for (page, label) in [
            (Page::Usage, "overview"),
            (Page::Processes, "processes"),
            (Page::Services, "services"),
        ] {
            popup.show(page);
            popup.save(&format!("{name}-{label}"));
            let rows = (scale * 90.0) as u32..(scale * 400.0) as u32;
            assert!(
                popup.ink(rows) > 500,
                "the {label} page draws something below its tabs ({name})"
            );
        }
    }
}

impl Popup {
    /// A press and release of the left button at (`x`, `y`) with the pointer arriving first and a frame between each step.
    fn click(&mut self, x: f32, y: f32) {
        use bingux_ui::embed::PointerButton;
        self.root.pointer_move(x, y);
        self.settle();
        self.root.pointer_down(x, y, PointerButton::Left);
        self.settle();
        self.root.pointer_up(x, y, PointerButton::Left);
        self.settle();
    }
}

/// Pressing a page tab asks for its page, at 1x and 2x: the tab's whole face takes the press, not only its label.
#[test]
fn pressing_a_tab_asks_for_its_page() {
    for scale in [1.0, 2.0] {
        let mut popup = popup((520.0, 640.0), scale, Scheme::PreferDark);
        popup.show(Page::Usage);
        // The tabs are three equal faces in the first 32 px under the card's edge and padding (1 + 16 px), over 520 - 34 px.
        let (width, top) = (520.0 - 2.0 * 17.0, 17.0 + 16.0);
        for (index, expected) in [(1.0, "Processes"), (2.0, "Services"), (0.0, "Usage")] {
            popup.actions.commands.borrow_mut().clear();
            popup.click(17.0 + width * (index + 0.5) / 3.0, top);
            let said = popup.actions.commands.borrow().clone();
            assert_eq!(
                said.len(),
                1,
                "one command for the {expected} tab at {scale}x, got {said:?}"
            );
            assert!(
                said[0].contains(expected),
                "{expected} was asked for: {said:?}"
            );
        }
    }
}

/// What a frame of the usage page costs in the steady state, as `paint_cost.rs` measures the calendar: a hover over the page, and
/// a new reading every half second. A measurement and not a check (`--ignored --nocapture`, release build).
#[test]
#[ignore = "a measurement"]
fn the_frames_of_a_hover_and_of_new_readings_cost() {
    let mut costs = common::Costs::default();
    let mut popup = popup((520.0, 640.0), 1.0, Scheme::PreferDark);
    popup.show(Page::Usage);
    for _round in 0..3 {
        for y in (30..620).step_by(50) {
            popup.root.pointer_move(120.0 + (y % 200) as f32, y as f32);
            for _ in 0..10 {
                costs.frame(&mut popup.root, &mut popup.pixels);
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }
    costs.report("usage hover");
    let mut readings = popup.model.metrics;
    for step in 0..12_i64 {
        let mut next = metrics();
        next.chart_time += step * 1000;
        if let Some(sample) = next.sample.as_mut() {
            sample.cpu = Some(20.0 + (step * 7 % 60) as f64);
        }
        readings.set(next);
        for _ in 0..16 {
            costs.frame(&mut popup.root, &mut popup.pixels);
            std::thread::sleep(Duration::from_millis(32));
        }
    }
    costs.report("usage readings");
}
