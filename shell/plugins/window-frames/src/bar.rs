//! The titlebar of a framed window: a bingux-ui root that mounts what an application mounts for a title-only window, and the
//! content the host paints it with.
//!
//! The root is `Screen::new(HeaderBar::new(title).slim(true).trailing(WindowControls))` with nothing in its content, as wide as the window
//! (`design/surfaces/window-frames.md`). Hover, press, focus and the dim of a window that is not the active one are
//! `WindowControl`'s and `HeaderBar`'s own, and the plugin states no height: the room the bar takes is where the layout put the
//! content, which is under the header and the hairline a `Screen` draws.
//!
//! [`Bar`] is the plugin's side of one bar and [`BarContent`] the host's ([`bingux_shell_host::Content`]): the host feeds the
//! content the compositor's pointer events and ticks it; the content hands each event to a [`Sink`] first, and what the tree asks
//! of its window ([`WindowRequest`]) after each tick.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Instant;

use bingux_shell_host::embed::EmbedContent;
use bingux_shell_host::{Caps, Content, Cursor, Damage, Frame, Input};
use bingux_ui::component::ComponentName;
use bingux_ui::embed::view::{IntoElement, rect};
use bingux_ui::embed::{Appearance, Shared, WindowRequest};
use bingux_ui::shell::{HeaderBar, Screen, WindowControls};

/// The name the root gives the element in the content of its screen: the room above it is the chrome, laid out by the screen.
const BODY: &str = "FrameBody";

/// The height the root is first laid out at, to find out how tall the chrome is. It is not the bar's height: the header and its
/// hairline are fixed whatever the root's, so any height above them gives the same answer, and the root is given the answer.
/// The bar is a slim header bar: a title and the window buttons, and nothing a taller bar would be needed for.
const PROBE_HEIGHT: f32 = 256.0;

/// What the plugin hears of a bar, before and after its root does.
pub trait Sink {
    /// An input event for the bar, before the root hears it.
    fn input(&self, input: &Input);

    /// What the tree asked of its window in a tick: a move, a minimise, a close, a double click on the bar.
    fn request(&self, request: WindowRequest);

    /// The root's layout gave the chrome its height. A root made while the host's font warm-up runs builds nothing until the warm-up
    /// ends, so a bar made then has no height at first: the plugin places the frame again, now that it has one.
    fn laid_out(&self);
}

/// What the plugin says of the window the bar is in, which the tree cannot know.
struct Inbox {
    title: Shared<String>,
    active: Cell<bool>,
    maximised: Cell<bool>,
}

/// One window button, as the layout has it.
#[derive(Clone, Debug, PartialEq)]
pub struct Button {
    /// Where it is on the bar, in logical pixels.
    pub rect: [f32; 4],
    /// What it does, as its accessible label says.
    pub label: String,
}

/// The plugin's side of one titlebar.
#[derive(Clone)]
pub struct Bar {
    inner: Rc<RefCell<EmbedContent>>,
    inbox: Rc<Inbox>,
    /// The room the chrome takes above the content, or 0 while the root has not been laid out.
    chrome: Rc<Cell<f32>>,
}

/// The host's side of one titlebar: what a [`Shell`](bingux_shell_host::Shell) paints into the bar's node.
pub struct BarContent {
    bar: Bar,
    sink: Rc<dyn Sink>,
    /// What the root was last told of the window.
    told: (bool, bool),
}

impl Bar {
    /// A bar for a window `width` logical pixels wide, titled `title`, drawn in `appearance` (the desktop's colour scheme and accent, which
    /// the content then follows), with the sink that hears it, and the content to mount.
    /// Builds the root and lays it out once. [`chrome`](Self::chrome) is known when the root has built, which is at once unless the
    /// root was made while the host's font warm-up ran (it builds when that ends: [`Sink::laid_out`] says when).
    pub fn new(
        title: &str,
        width: f32,
        sink: Rc<dyn Sink>,
        caps: Caps,
        appearance: Appearance,
    ) -> (Self, Box<dyn Content>) {
        let inbox = Rc::new(Inbox {
            title: Shared::new(title.to_owned()),
            active: Cell::new(true),
            maximised: Cell::new(false),
        });
        let shared = inbox.title.clone();
        let mut content = EmbedContent::new(
            move || {
                Screen::new(
                    HeaderBar::new(shared.use_value())
                        .slim(true)
                        .trailing(WindowControls),
                )
                .content(rect().component(BODY))
                .into_element()
            },
            (width, PROBE_HEIGHT),
            1.0,
            appearance,
        );
        content.set_reduced_motion(caps.reduced_motion);
        // Secondary clicks on the bar are the window's titlebar actions.
        content.forward_secondary_buttons(true);
        content.tick(Instant::now());
        let chrome = Rc::new(Cell::new(Self::measure(&content)));
        content.resize(f64::from(width), f64::from(chrome.get()), 1.0, &caps);
        let bar = Self {
            inner: Rc::new(RefCell::new(content)),
            inbox,
            chrome,
        };
        let handed = BarContent {
            bar: bar.clone(),
            sink,
            told: (true, false),
        };
        (bar, Box::new(handed))
    }

    /// How much room the chrome takes above the content: where the layout put the content of the screen, or 0 when the root has
    /// not been laid out.
    fn measure(content: &EmbedContent) -> f32 {
        content
            .root()
            .components(BODY)
            .first()
            .map_or(0.0, |body| body.rect.y)
    }

    /// Reads the chrome from the layout of a root that had none when the bar was made. True when it has one now.
    fn learn_chrome(&self, content: &EmbedContent) -> bool {
        if self.chrome.get() > 0.0 {
            return false;
        }
        let measured = Self::measure(content);
        self.chrome.set(measured);
        measured > 0.0
    }

    /// The room the bar takes above the window's content, in logical pixels: the header and the hairline under it, as the layout
    /// of the root came out. 0 until the root has been laid out.
    pub fn chrome(&self) -> f32 {
        self.chrome.get()
    }

    /// The window's title.
    pub fn set_title(&self, title: &str) -> bool {
        self.inbox.title.set(title.to_owned())
    }

    /// The window's title.
    pub fn title(&self) -> String {
        self.inbox.title.get()
    }

    /// Whether the window is the one with the keyboard. True if this changed it.
    pub fn set_active(&self, active: bool) -> bool {
        self.inbox.active.replace(active) != active
    }

    /// Whether the window fills its output. True if this changed it.
    pub fn set_maximised(&self, maximised: bool) -> bool {
        self.inbox.maximised.replace(maximised) != maximised
    }

    /// The three window buttons as the layout has them, in the order they sit.
    pub fn buttons(&self) -> Vec<Button> {
        self.inner
            .borrow()
            .root()
            .components("WindowControl")
            .into_iter()
            .map(|control| Button {
                rect: [
                    control.rect.x,
                    control.rect.y,
                    control.rect.width,
                    control.rect.height,
                ],
                label: control.label,
            })
            .collect()
    }
}

impl Content for BarContent {
    fn resize(&mut self, width: f64, height: f64, scale: f64, caps: &Caps) {
        self.bar
            .inner
            .borrow_mut()
            .resize(width, height, scale, caps);
    }

    fn input(&mut self, input: &Input) {
        self.sink.input(input);
        self.bar.inner.borrow_mut().input(input);
    }

    fn tick(&mut self, now: Instant) {
        let (active, maximised) = (self.bar.inbox.active.get(), self.bar.inbox.maximised.get());
        let (requests, laid_out) = {
            let mut inner = self.bar.inner.borrow_mut();
            if self.told.0 != active {
                inner.root_mut().set_window_active(active);
            }
            if self.told.1 != maximised {
                inner.root_mut().set_maximized(maximised);
            }
            inner.tick(now);
            let laid_out = self.bar.learn_chrome(&inner);
            (inner.root_mut().take_requests(), laid_out)
        };
        self.told = (active, maximised);
        // The sink may call into the compositor: the root is not borrowed while it does.
        if laid_out {
            self.sink.laid_out();
        }
        for request in requests {
            self.sink.request(request);
        }
    }

    fn next_frame_due(&self) -> Option<Instant> {
        self.bar.inner.borrow().next_frame_due()
    }

    fn render(&mut self, frame: &mut Frame) -> Damage {
        self.bar.inner.borrow_mut().render(frame)
    }

    fn cursor(&self) -> Cursor {
        self.bar.inner.borrow().cursor()
    }

    fn label(&self) -> String {
        self.bar.title()
    }

    fn set_waker(&mut self, waker: bingux_shell_host::Waker) {
        self.bar.inner.borrow_mut().set_waker(waker);
    }
}
