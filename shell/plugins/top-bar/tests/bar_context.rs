//! The bar's `context` setting: what the bar draws and what it lets be used where it runs (the desktop, the lock screen, the
//! greeter, or a host that comes before a login such as the installer). The bar is drawn by an embed root with actions that record
//! what was asked of them.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use bingux_shell_panes::ui::{
    Actions as PaneActions, CalendarCommand, MetricsCommand, ServicesCommand, Tip,
};
use bingux_shell_top_bar::config::{Config, Context};
use bingux_shell_top_bar::model::{Capture, Model, Privacy, TrayItem};
use bingux_shell_top_bar::ui::bar::{Bar, Join};
use bingux_shell_top_bar::ui::{Actions, Ctx, Slot, TrayClick};
use bingux_ui::desktop::{AnchorRect, desktop_scope};
use bingux_ui::embed::view::WritableUtils;
use bingux_ui::embed::{Appearance, EmbedRoot, PointerButton};

const WIDTH: f32 = 1920.0;

/// Remembers what the bar asked for.
#[derive(Default)]
struct Heard {
    searches: Cell<u32>,
    pressed: RefCell<Vec<Slot>>,
}

impl Actions for Heard {
    fn toggle_search(&self) {
        self.searches.set(self.searches.get() + 1);
    }
    fn press(&self, slot: Slot) {
        self.pressed.borrow_mut().push(slot);
    }
    fn metrics_page(&self, _: bool) {}
    fn area(&self, _: Slot, _: AnchorRect) {}
    fn hover(&self, _: Slot, _: bool) {}
    fn tray_click(&self, _: &str, _: TrayClick) {}
    fn tray_menu_event(&self, _: &str, _: i32, _: bingux_sni::MenuEvent) {}
    fn select_keyboard(&self, _: usize) {}
    fn select_workspace(&self, _: &str) {}
    fn tray_scroll(&self, _: &str, _: f64) {}
    fn volume(&self, _: f64) {}
    fn stop_sharing(&self) {}
    fn stop_capture(&self, _: Option<i64>) {}
}

impl PaneActions for Heard {
    fn row_tip(&self, _: Option<(String, AnchorRect, Tip)>) {}
    fn metrics(&self, _: MetricsCommand) {}
    fn services(&self, _: ServicesCommand) {}
    fn calendar(&self, _: CalendarCommand) {}
}

struct Rig {
    root: EmbedRoot,
    heard: Rc<Heard>,
    pixels: Vec<u8>,
}

/// The bar of `context` with a tray item, a microphone in use and a recording under way: everything a context may leave out.
fn rig(context: Context) -> Rig {
    let config = Config {
        context,
        ..Config::default()
    };
    let model = Model::new(&config);
    let (mut tray, mut privacy, mut capture) = (model.tray, model.privacy, model.capture);
    tray.set(vec![TrayItem {
        key: "item".to_owned(),
        name: "An application".to_owned(),
        icon: "applications-other-symbolic".to_owned(),
        pixmap: None,
        has_menu: false,
        only_menu: false,
        fallback_glyph: false,
    }]);
    privacy.set(Privacy {
        available: true,
        microphone: true,
        ..Privacy::default()
    });
    capture.set(Capture {
        state: "recording".to_owned(),
        elapsed: "0:07".to_owned(),
        ..Capture::default()
    });
    let heard = Rc::new(Heard::default());
    let ctx = Ctx::new(model, heard.clone(), config.clone());
    let mut root = EmbedRoot::new(
        move || {
            desktop_scope(Bar {
                ctx: ctx.clone(),
                width: WIDTH,
                join: Join::default(),
            })
        },
        (WIDTH, 32.0),
        1.0,
        Appearance::default(),
    );
    root.set_clear_color([0, 0, 0, 255]);
    let mut rig = Rig {
        pixels: vec![0; root.pixel_buffer_len()],
        root,
        heard,
    };
    rig.settle();
    rig
}

impl Rig {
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

    /// Where the control named `label` is, as its middle.
    fn middle_of(&self, label: &str) -> (f32, f32) {
        let found = self
            .root
            .components("Pill")
            .into_iter()
            .find(|found| found.label == label)
            .unwrap_or_else(|| panic!("a control named {label:?} is drawn"));
        (
            found.rect.x + found.rect.width / 2.0,
            found.rect.y + found.rect.height / 2.0,
        )
    }

    /// A press and release of the left button over the control named `label`.
    fn click(&mut self, label: &str) {
        let (x, y) = self.middle_of(label);
        self.root.pointer_move(x, y);
        self.settle();
        self.root.pointer_down(x, y, PointerButton::Left);
        self.settle();
        self.root.pointer_up(x, y, PointerButton::Left);
        self.settle();
    }

    /// Whether a pill labelled `label` is drawn.
    fn has(&self, label: &str) -> bool {
        self.root
            .components("Pill")
            .iter()
            .any(|found| found.label == label)
    }

    /// How many activity indicators are drawn: the privacy marks and the recording.
    fn indicators(&self) -> usize {
        self.root.components("ActivityIndicator").len()
    }
}

#[test]
fn the_desktop_draws_every_control_and_all_of_them_work() {
    let mut rig = rig(Context::Desktop);
    assert!(rig.has("An application"), "the tray item is drawn");
    assert_eq!(rig.indicators(), 2, "the microphone mark and the recording");
    for label in ["Control Centre", "Notifications", "Search"] {
        assert!(rig.has(label), "{label} is drawn");
    }
    rig.click("Search");
    rig.click("Notifications");
    assert_eq!(rig.heard.searches.get(), 1);
    assert_eq!(*rig.heard.pressed.borrow(), [Slot::Bell]);
}

#[test]
fn a_kiosk_leaves_out_the_tray_the_marks_and_the_recording() {
    let rig = rig(Context::Kiosk);
    assert!(!rig.has("An application"), "the tray is left out");
    assert!(
        !rig.has("More status controls"),
        "nothing moves into More, so there is no More button"
    );
    assert_eq!(rig.indicators(), 0, "no marks and no recording");
    for label in ["Control Centre", "Notifications", "Search"] {
        assert!(rig.has(label), "{label} is drawn");
    }
}

#[test]
fn a_kiosk_shows_the_search_button_and_the_bell_and_they_do_nothing() {
    let mut rig = rig(Context::Kiosk);
    rig.click("Search");
    rig.click("Notifications");
    assert_eq!(rig.heard.searches.get(), 0, "the search button is inert");
    assert!(
        rig.heard.pressed.borrow().is_empty(),
        "the bell is inert: {:?}",
        rig.heard.pressed.borrow()
    );
}

#[test]
fn a_kiosk_keeps_the_clock_and_the_controls_pill_live() {
    let mut rig = rig(Context::Kiosk);
    let clock = rig
        .root
        .components("Pill")
        .into_iter()
        .find(|found| found.label.starts_with("Calendar"))
        .expect("the clock is drawn")
        .label;
    rig.click(&clock);
    rig.click("Control Centre");
    assert_eq!(
        *rig.heard.pressed.borrow(),
        [Slot::Clock, Slot::Controls],
        "the clock and the controls pill answer"
    );
}

#[test]
fn the_lock_screen_keeps_the_bell_and_the_marks_and_the_greeter_keeps_neither() {
    let locked = rig(Context::Locked);
    assert_eq!(locked.indicators(), 1, "the microphone mark, no recording");
    assert!(locked.has("Notifications") && !locked.has("An application"));
    let greeter = rig(Context::Greeter);
    assert_eq!(greeter.indicators(), 0);
    assert!(!greeter.has("An application"));
}

/// The More popup is planned when the bar asks for it, in the plugin's own code and not while a component renders. The widths of
/// the privacy and recording marks read the icon size, which reads the size class: with no window around it, that is the default
/// class and not a panic.
#[test]
fn the_overflow_plan_with_the_privacy_and_recording_marks_needs_no_component() {
    let config = Config::default();
    let model = Model::new(&config);
    let (mut privacy, mut capture) = (model.privacy, model.capture);
    privacy.set(Privacy {
        available: true,
        microphone: true,
        camera: true,
        ..Privacy::default()
    });
    capture.set(Capture {
        state: "recording".to_owned(),
        elapsed: "0:07".to_owned(),
        ..Capture::default()
    });
    let narrow = bingux_shell_top_bar::ui::bar::overflowed(&model, &config, 200.0);
    let wide = bingux_shell_top_bar::ui::bar::overflowed(&model, &config, WIDTH);
    assert!(wide.len() <= narrow.len());
}

impl Rig {
    /// The colour of the pixel at (`x`, `y`) as the buffer holds it.
    fn pixel(&self, x: usize, y: usize) -> [u8; 4] {
        let at = (y * WIDTH as usize + x) * 4;
        [
            self.pixels[at],
            self.pixels[at + 1],
            self.pixels[at + 2],
            self.pixels[at + 3],
        ]
    }
}

/// Where no control is: between the search button and the clock, in the middle of the bar's height and on its bottom row, where
/// the divider is.
const EMPTY: [(usize, usize); 2] = [(700, 16), (700, 31)];

#[test]
fn the_desktop_and_the_lock_screen_draw_the_bars_glass_and_divider() {
    for context in [Context::Desktop, Context::Locked] {
        let rig = rig(context);
        for (x, y) in EMPTY {
            assert_ne!(
                rig.pixel(x, y),
                [0, 0, 0, 255],
                "{context:?}: the bar's glass is over the clear colour at ({x}, {y})"
            );
        }
    }
}

#[test]
fn the_greeter_and_the_kiosk_bar_leaves_the_picture_behind_to_show() {
    for context in [Context::Greeter, Context::Kiosk] {
        let rig = rig(context);
        for (x, y) in EMPTY {
            assert_eq!(
                rig.pixel(x, y),
                [0, 0, 0, 255],
                "{context:?}: nothing is drawn behind the controls at ({x}, {y})"
            );
        }
    }
}
