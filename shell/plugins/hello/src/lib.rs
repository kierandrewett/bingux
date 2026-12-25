//! `hello`: a native plugin that exists to test `bingux-shell-host` in real sessions.
//!
//! It shows a bar along the top of every output with one menu button and a small swatch in the accent colour, drawn by
//! bingux-ui. Both follow the desktop's colour scheme and accent as they change. Clicking the button opens its
//! menu below it as a popup of the host: a card with rounded corners, a shadow, a border and the blur behind it. A click
//! outside the menu or Escape closes it, and so does choosing an item.
//!
//! ```kdl
//! hello {
//!     path "/path/to/libbingux_shell_hello.so"
//!     bar-height 32      // logical pixels, default 32
//!     menu-items 8       // rows in the menu, default 8
//!     menu-wide true     // long labels, so the card is wide (for measuring big popups)
//!     probe true         // log the time of each frame and of its writing, for docs/desktop-testing.md
//! }
//! ```
//!
//! With `probe`, each picture is timed from the start of its render to the end of it and logged as
//! `hello-probe: write ...`; and each presented frame the compositor reports for an output (`frame_sequence`, switched on
//! with `frame_events`) logs how long after the last write it was told, as `hello-probe: shown ...`. The second number
//! is the time to the first frame the compositor presented after the write, which is the picture's if the write was the
//! only change.
//!
//! Two exports exist for the tests of panic containment: `hello::panic` panics in a callback, and `hello::panic-in-render` makes
//! the next render of a surface panic in the middle of a turn of the shell.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use bingux_shell_host::Say;
use bingux_shell_host::embed::{EmbedContent, EmbedPopups};
use bingux_shell_host::{
    Anchor, Attach, Band, Blur, Border, Caps, Content, Cursor, Curve, Damage, Edge, Frame, Input,
    Look, PopupMotion, Rgba, Shadow, Size, SurfaceSpec, Waker,
};
use bingux_ui::embed::Appearance;
use gnoblin::{Gnoblin, Host, LogLevel, Val};

/// The bar's height in logical pixels.
const BAR_HEIGHT: u32 = 32;

const EDGE: Rgba = Rgba::new(255, 255, 255, 40);
const SHADOW: Rgba = Rgba::new(0, 0, 0, 110);

/// What the bar is drawn with.
mod bar {
    use bingux_ui::embed::view::{ChildrenExt, Component, ContainerSizeExt, IntoElement, rect};
    use bingux_ui::prelude::{hstack, menu_button, menu_item, menu_separator, use_tokens};
    use bingux_ui::style::{Dim, Paint, Radius, S1, S2, Tw, bg, h, p, rounded, w};

    /// The bar: one menu button and the accent swatch on the theme's background.
    #[derive(Clone, PartialEq)]
    pub struct Bar {
        pub items: usize,
        pub wide: bool,
    }

    impl Component for Bar {
        fn render(&self) -> impl IntoElement {
            let tokens = use_tokens();
            let mut items = Vec::new();
            for number in 1..=self.items {
                if number == self.items.div_ceil(2) + 1 {
                    items.push(menu_separator());
                }
                let label = if self.wide {
                    format!("Menu item {number}, with a label long enough to make the card wide")
                } else {
                    format!("Menu item {number}")
                };
                items.push(menu_item(label, |_| {}));
            }
            hstack(S2)
                .expanded()
                .tw(&tokens, &[bg(Paint::Bg), p(S1)])
                .child(rect().child(menu_button("Hello", items)))
                .child(rect().tw(
                    &tokens,
                    &[
                        w(Dim::Box6),
                        h(Dim::Box6),
                        bg(Paint::Accent),
                        rounded(Radius::Mark),
                    ],
                ))
        }
    }
}

/// The last picture written, until the compositor presents a frame.
struct Written {
    at: Instant,
    label: &'static str,
}

thread_local! {
    static WRITTEN: RefCell<Option<Written>> = const { RefCell::new(None) };
    static PROBE: Cell<bool> = const { Cell::new(false) };
    /// Set by `hello::panic-in-render`: the next render of the bar or a popup panics, once.
    static PANIC_NEXT: Cell<bool> = const { Cell::new(false) };
}

/// A content that times its inner content's renders when `probe` is on, and passes everything else through.
struct Probed {
    inner: Box<dyn Content>,
    label: &'static str,
    host: Host,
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
        assert!(
            !PANIC_NEXT.replace(false),
            "hello: a panic in a render, asked for by hello::panic-in-render"
        );
        let started = Instant::now();
        let damage = self.inner.render(frame);
        let took = started.elapsed();
        let stages = PROBE.get().then(bingux_ui::embed::take_frame_stages);
        if let Some(stages) = stages.filter(|_| !damage.is_empty()) {
            self.pixels = (frame.width(), frame.height());
            WRITTEN.with(|written| {
                *written.borrow_mut() = Some(Written {
                    at: Instant::now(),
                    label: self.label,
                })
            });
            let (width, height) = self.pixels;
            self.host.say(
                LogLevel::Info,
                &format!(
                    "hello-probe: write {} {width}x{height} damage_rects={} render_us={} layout_us={} paint_us={} compare_us={}",
                    self.label,
                    damage.0.len(),
                    took.as_micros(),
                    (stages.layout_ms.iter().sum::<f64>() * 1000.0) as u64,
                    (stages.paint_ms.iter().sum::<f64>() * 1000.0) as u64,
                    (stages.compare_ms.iter().sum::<f64>() * 1000.0) as u64,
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

    fn attached(&mut self, attach: &Attach) {
        self.inner.attached(attach);
    }

    fn set_waker(&mut self, waker: Waker) {
        self.inner.set_waker(waker);
    }

    fn wants_keyboard(&self) -> bool {
        self.inner.wants_keyboard()
    }
}

fn probed(inner: Box<dyn Content>, label: &'static str, host: Host) -> Box<dyn Content> {
    Box::new(Probed {
        inner,
        label,
        host,
        pixels: (0, 0),
    })
}

/// A config setting that is a whole number.
fn whole(block: &gnoblin::config::Block, name: &str, default: u32) -> u32 {
    block
        .get(name)
        .ok()
        .flatten()
        .and_then(|node| node.int().ok())
        .and_then(|number| u32::try_from(number).ok())
        .filter(|number| *number > 0)
        .unwrap_or(default)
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

#[gnoblin::main]
fn main(g: &Gnoblin) -> gnoblin::Result<()> {
    let block = g.config()?;
    let items = whole(&block, "menu-items", 8) as usize;
    let wide = block
        .get("menu-wide")
        .ok()
        .flatten()
        .and_then(|node| node.bool().ok())
        .unwrap_or(false);
    let bar_height = whole(&block, "bar-height", BAR_HEIGHT);
    let probe = block
        .get("probe")
        .ok()
        .flatten()
        .and_then(|node| node.bool().ok())
        .unwrap_or(false);
    PROBE.set(probe);
    if probe {
        bingux_ui::embed::time_frame_stages();
    }
    // What the tests of containment use: a panic in a plugin callback and a panic in the middle of a turn of the shell.
    g.host()
        .export("hello::panic", |_| -> gnoblin::Result<Val> {
            panic!("hello: a panic in a callback, asked for by hello::panic")
        })?;
    g.host().export("hello::panic-in-render", |_| {
        PANIC_NEXT.set(true);
        Ok(Val::Bool(true))
    })?;
    let host = g.host().clone();
    if probe {
        for output in g.host().outputs()? {
            output.set("frame_events", true)?;
        }
        let log = host.clone();
        g.host()
            .on_class_property_changed("screen", "frame_sequence", move |_, screen, _| {
                let Some(written) = WRITTEN.with(|written| written.borrow_mut().take()) else {
                    return;
                };
                let waited: Duration = written.at.elapsed();
                let drew = screen.get_f64("frame_last_draw_ms").unwrap_or(f64::NAN);
                log.say(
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
            let popups = EmbedPopups::new(
                attach.handle.clone(),
                |_, _| popup_look(),
                Some(PopupMotion {
                    seconds: 0.18,
                    curve: Curve::OutCubic,
                    slide: 8.0,
                    close: None,
                }),
            );
            let popup_host = host.clone();
            popups.set_wrap(move |content| probed(content, "popup", popup_host.clone()));
            let mut content = EmbedContent::new(
                move || bar::Bar { items, wide },
                (attach.output.width as f32, bar_height as f32),
                attach.output.scale,
                Appearance::default(),
            );
            popups.bind(content.id(), attach);
            content
                .root_mut()
                .set_popup_backend(Rc::new(popups.clone()));
            content.tidy(&popups);
            probed(Box::new(content), "bar", host.clone())
        });
        shell.add_surface(spec, factory);
    })
}
