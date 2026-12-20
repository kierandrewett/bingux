//! `hello`: a program plugin that exists to test `bingux-shell-host` in real sessions.
//!
//! It shows a bar along the top of every output with one button. Clicking the button opens a popup below it: a card with
//! rounded corners, a shadow, a border and the blur behind it, and three rows, the last of which closes it. Clicking outside
//! the popup or pressing Escape closes it too.
//!
//! ```kdl
//! hello {
//!     path "/path/to/bingux-shell-hello"
//!     popup-width 400    // logical pixels, default 320
//!     popup-height 600   // default 240
//!     probe true         // log the time of each frame and of its writing, for docs/desktop-testing.md
//! }
//! ```
//!
//! The colours are test colours, not the shell's: this plugin draws with the host's placeholder content until a bingux-ui
//! component can stand in its place.
//!
//! With `probe`, each picture is timed from the start of its render to the end of it and logged as
//! `hello-probe: write ...`; and each presented frame the compositor reports for an output (`frame_sequence`, switched on
//! with `frame_events`) logs how long after the last write it was told, as `hello-probe: shown ...`. The second number
//! is the time to the first frame the compositor presented after the write, which is the picture's if the write was the
//! only change.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use bingux_shell_host::{
    Align, Anchor, Attach, Band, Block, Blur, Border, Caps, Content, Cursor, Curve, Damage, Edge,
    Frame, Handle, Input, Look, Placeholder, PopupId, PopupMotion, PopupSpec, Rect, Rgba, Shadow,
    Side, Size, SurfaceSpec,
};
use gnoblin::{Gnoblin, LogLevel, Poster};

/// The bar's height in logical pixels.
const BAR_HEIGHT: u32 = 32;

/// The bar's one button, in the bar's own logical pixels.
const BUTTON: Rect = Rect::new(8.0, 4.0, 96.0, 24.0);

const BAR: Rgba = Rgba::new(28, 28, 32, 255);
const BUTTON_IDLE: Rgba = Rgba::new(70, 120, 200, 255);
const BUTTON_HOVER: Rgba = Rgba::new(100, 150, 230, 255);
const BUTTON_PRESSED: Rgba = Rgba::new(40, 90, 170, 255);
const CARD: Rgba = Rgba::new(34, 34, 40, 190);
const ROW_IDLE: Rgba = Rgba::new(255, 255, 255, 24);
const ROW_HOVER: Rgba = Rgba::new(255, 255, 255, 70);
const ROW_PRESSED: Rgba = Rgba::new(255, 255, 255, 110);
const EDGE: Rgba = Rgba::new(255, 255, 255, 40);
const SHADOW: Rgba = Rgba::new(0, 0, 0, 110);

/// The popup rows' height and the gap around them, in logical pixels.
const ROW: f64 = 40.0;
const GAP: f64 = 8.0;

/// The last picture written, until the compositor presents a frame.
struct Written {
    at: Instant,
    label: &'static str,
}

thread_local! {
    static WRITTEN: RefCell<Option<Written>> = const { RefCell::new(None) };
    static PROBE: Cell<bool> = const { Cell::new(false) };
}

/// A content that times its inner content's renders when `probe` is on, and passes everything else through.
struct Probed {
    inner: Box<dyn Content>,
    label: &'static str,
    poster: Poster,
    pixels: (u32, u32),
}

impl Content for Probed {
    fn resize(&mut self, width: f64, height: f64, scale: f64, caps: &Caps) {
        self.inner.resize(width, height, scale, caps);
    }

    fn input(&mut self, input: &Input) {
        self.inner.input(input);
    }

    fn tick(&mut self, now: Instant) {
        self.inner.tick(now);
    }

    fn next_frame_due(&self) -> Option<Instant> {
        self.inner.next_frame_due()
    }

    fn render(&mut self, frame: &mut Frame) -> Damage {
        let started = Instant::now();
        let damage = self.inner.render(frame);
        let took = started.elapsed();
        if PROBE.get() && !damage.is_empty() {
            self.pixels = (frame.width(), frame.height());
            WRITTEN.with(|written| {
                *written.borrow_mut() = Some(Written {
                    at: Instant::now(),
                    label: self.label,
                })
            });
            let (width, height) = self.pixels;
            self.poster.log_at(
                LogLevel::Info,
                &format!(
                    "hello-probe: write {} {width}x{height} damage_rects={} render_us={}",
                    self.label,
                    damage.0.len(),
                    took.as_micros()
                ),
            );
        }
        damage
    }

    fn cursor(&self) -> Cursor {
        self.inner.cursor()
    }

    fn label(&self) -> String {
        self.inner.label()
    }

    fn motion_ended(&mut self, property: &str, completed: bool) {
        self.inner.motion_ended(property, completed);
    }
}

fn probed(inner: Box<dyn Content>, label: &'static str, poster: Poster) -> Box<dyn Content> {
    Box::new(Probed {
        inner,
        label,
        poster,
        pixels: (0, 0),
    })
}

/// A config setting that is a whole number of pixels.
fn pixels(block: &gnoblin::config::Block, name: &str, default: f64) -> f64 {
    block
        .get(name)
        .ok()
        .flatten()
        .and_then(|node| node.int().ok())
        .filter(|pixels| *pixels > 0)
        .map_or(default, |pixels| pixels as f64)
}

fn popup_look() -> Look {
    Look {
        radius: 12.0,
        background: None,
        shadows: vec![Shadow {
            offset_x: 0.0,
            offset_y: 6.0,
            blur: 24.0,
            spread: 0.0,
            colour: SHADOW,
            inset: false,
        }],
        borders: vec![Border {
            width: 1.0,
            offset: 0.0,
            colour: EDGE,
            inset: true,
        }],
        blur: Some(Blur::default()),
    }
}

/// The popup: a card of three rows. The last row closes it.
fn popup_content(
    handle: Handle,
    size: (f64, f64),
    id: Rc<Cell<Option<PopupId>>>,
    poster: Poster,
) -> Box<dyn Content> {
    let blocks = (0..3)
        .map(|row| Block {
            rect: Rect::new(
                GAP,
                GAP + f64::from(row) * (ROW + GAP),
                size.0 - 2.0 * GAP,
                ROW,
            ),
            idle: ROW_IDLE,
            hover: ROW_HOVER,
            pressed: ROW_PRESSED,
        })
        .collect();
    let card = Placeholder::new(
        CARD,
        blocks,
        "Hello popup",
        move |row| {
            if row == 2
                && let Some(id) = id.get()
            {
                handle.close_popup(id);
            }
        },
        |_| {},
    );
    probed(Box::new(card), "popup", poster)
}

#[gnoblin::main]
fn main(g: &Gnoblin) -> gnoblin::Result<()> {
    let block = g.config()?;
    let popup_size = (
        pixels(&block, "popup-width", 320.0),
        pixels(&block, "popup-height", 240.0),
    );
    let bar_height = pixels(&block, "bar-height", f64::from(BAR_HEIGHT)) as u32;
    let probe = block
        .get("probe")
        .ok()
        .flatten()
        .and_then(|node| node.bool().ok())
        .unwrap_or(false);
    PROBE.set(probe);
    let poster = g.host().poster();
    if probe {
        for output in g.host().outputs()? {
            output.set("frame_events", true)?;
        }
        g.host()
            .on_class_property_changed("screen", "frame_sequence", move |_, screen, _| {
                let Some(written) = WRITTEN.with(|written| written.borrow_mut().take()) else {
                    return;
                };
                let waited: Duration = written.at.elapsed();
                let drew = screen.get_f64("frame_last_draw_ms").unwrap_or(f64::NAN);
                poster.log_at(
                    LogLevel::Info,
                    &format!(
                        "hello-probe: shown {} after_write_us={} compositor_draw_ms={drew}",
                        written.label,
                        waited.as_micros()
                    ),
                );
            })?;
    }
    bingux_shell_host::start(g, move |shell| {
        let mut spec = SurfaceSpec::new(
            "hello-bar",
            Band::Top,
            Anchor::TOP_BAR,
            Size {
                width: 0,
                height: bar_height,
            },
        );
        spec.exclusive = Some(Edge::Top);
        let factory = Box::new(move |attach: &Attach| -> Box<dyn Content> {
            let handle = attach.handle.clone();
            let (origin_x, origin_y) = (attach.output.x, attach.output.y);
            let block = Block {
                rect: BUTTON,
                idle: BUTTON_IDLE,
                hover: BUTTON_HOVER,
                pressed: BUTTON_PRESSED,
            };
            let bar = Placeholder::new(
                BAR,
                vec![block],
                "Hello bar",
                move |_| {
                    let anchor = Rect::new(
                        origin_x + BUTTON.x,
                        origin_y + BUTTON.y,
                        BUTTON.width,
                        BUTTON.height,
                    );
                    let mut popup = PopupSpec::new("hello-popup", anchor, popup_size);
                    popup.side = Side::Below;
                    popup.align = Align::Start;
                    popup.gap = 6.0;
                    popup.look = popup_look();
                    popup.grab = true;
                    popup.motion = Some(PopupMotion {
                        seconds: 0.18,
                        curve: Curve::OutCubic,
                        slide: 8.0,
                    });
                    let id = Rc::new(Cell::new(None));
                    let content = popup_content(handle.clone(), popup_size, Rc::clone(&id), poster);
                    id.set(Some(handle.open_popup(popup, content)));
                },
                |_| {},
            );
            probed(Box::new(bar), "bar", poster)
        });
        shell.add_surface(spec, factory);
    })
}
