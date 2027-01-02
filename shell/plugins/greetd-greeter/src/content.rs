//! The contents of the greeter's two surfaces: the card, a bingux-ui root of [`crate::ui`] on a node of its own that takes the
//! keyboard, and the backdrop of an output, a root that draws the tint, the picture and the scrim as large as the output.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Instant;

use bingux_shell_host::embed::EmbedContent;
use bingux_shell_host::{
    Attach, Border, Caps, Content, Cursor, Damage, Frame, Handle, Input, Look, Margin, OutputInfo,
    Rgba, Size, SurfaceId, Waker,
};
use bingux_ui::desktop::KioskMetrics;
use bingux_ui::embed::{Appearance, Shared};

use crate::core::Core;
use crate::ui::{self, BODY_HEIGHT};

/// The card's corners and its 1 px outline of white at 0.12, as node effects (`KioskCard.qml:29-31`): the buffer is tight to the card.
pub fn card_look(_: &Appearance, _: &Caps) -> Look {
    Look {
        radius: f64::from(bingux_ui::desktop::CARD_RADIUS),
        background: None,
        shadows: Vec::new(),
        borders: vec![Border {
            width: 1.0,
            offset: 0.0,
            colour: Rgba::new(255, 255, 255, 31),
            inset: true,
        }],
        blur: None,
    }
}

/// The card of a display of `output`'s size: where it is and how big. The compact card is 420 wide (or the display less 40) and
/// sits 4% of the height below the middle, whatever the bar reserves (`KioskScreen.qml:148`).
pub fn place(output: &OutputInfo, footer: bool) -> (KioskMetrics, Size, Margin) {
    let metrics = KioskMetrics::compact(
        (output.width as f32, output.height as f32),
        0.0,
        BODY_HEIGHT,
    )
    .with_footer(footer);
    let (size, margin) = placement(&metrics);
    (metrics, size, margin)
}

/// The size of the card's surface and its margin from the top left corner of the display.
fn placement(metrics: &KioskMetrics) -> (Size, Margin) {
    let (width, height) = metrics.frame();
    let (x, y) = metrics.origin();
    (
        Size {
            width: width as u32,
            height: height as u32,
        },
        Margin {
            top: y.max(0.0) as u32,
            left: x.max(0.0) as u32,
            ..Margin::default()
        },
    )
}

pub struct CardContent {
    core: Rc<RefCell<Core>>,
    inner: EmbedContent,
    handle: Handle,
    surface: Rc<Cell<Option<SurfaceId>>>,
    /// The card's frame as the surface was last given it: the card is shorter on the pages that have no button in the footer.
    placed: (f32, f32),
}

impl CardContent {
    pub fn new(
        core: Rc<RefCell<Core>>,
        attach: &Attach,
        surface: Rc<Cell<Option<SurfaceId>>>,
    ) -> Self {
        let (view, bus) = {
            let core = core.borrow();
            (core.view.clone(), core.bus.clone())
        };
        let footer = core.borrow().metrics().has_footer();
        let (metrics, size, margin) = place(&attach.output, footer);
        core.borrow_mut().set_look(metrics, false, false);
        let mut inner = ui::card_for(&view, &bus, metrics.frame(), attach.output.scale);
        inner.follow_look(card_look);
        inner.attached(attach);
        if let Some(id) = surface.get() {
            attach.handle.set_surface(id, Some(size), Some(margin));
        }
        Self {
            core,
            inner,
            handle: attach.handle.clone(),
            surface,
            placed: metrics.frame(),
        }
    }
}

impl CardContent {
    /// The card is as tall as the page on show makes it. Its surface follows, tight to the card, and stays centred.
    fn follow_pages(&mut self) {
        let Ok(core) = self.core.try_borrow() else {
            return;
        };
        let metrics = core.metrics();
        if metrics.frame() == self.placed {
            return;
        }
        self.placed = metrics.frame();
        let (size, margin) = placement(&metrics);
        if let Some(id) = self.surface.get() {
            self.handle.set_surface(id, Some(size), Some(margin));
        }
    }
}

impl Content for CardContent {
    fn resize(&mut self, width: f64, height: f64, scale: f64, caps: &Caps) {
        // A flat renderer is reduced motion too, as `Theme.reducedMotion` has it.
        let reduced = caps.reduced_motion || !caps.program;
        if let Ok(mut core) = self.core.try_borrow_mut() {
            let metrics = core.metrics();
            core.set_look(metrics, !caps.program, reduced);
        }
        self.inner.set_reduced_motion(reduced);
        self.inner.resize(width, height, scale, caps);
    }

    fn input(&mut self, input: &Input) {
        self.inner.input(input);
    }

    fn tick(&mut self, now: Instant) {
        let pump =
            |core: &Rc<RefCell<Core>>| core.try_borrow_mut().is_ok_and(|mut core| core.pump());
        pump(&self.core);
        self.inner.tick(now);
        // The tree handles the input queued for it in its own tick and answers in messages: take those in the same turn, so that
        // the last key a person typed is in the greeter (and the button it enables is on the card) before the turn ends.
        if pump(&self.core) {
            self.inner.tick(now);
        }
        self.follow_pages();
    }

    fn next_frame_due(&self) -> Option<Instant> {
        self.inner.next_frame_due()
    }

    fn render(&mut self, frame: &mut Frame) -> Damage {
        self.inner.render(frame)
    }

    fn cursor(&self) -> Cursor {
        self.inner.cursor()
    }

    fn label(&self) -> String {
        self.core
            .try_borrow()
            .map(|core| core.greeter().chrome().title)
            .unwrap_or_default()
    }

    fn output_changed(&mut self, output: &OutputInfo) {
        let footer = self
            .core
            .try_borrow()
            .ok()
            .is_none_or(|core| core.metrics().has_footer());
        let (metrics, size, margin) = place(output, footer);
        if let Ok(mut core) = self.core.try_borrow_mut() {
            core.set_look(metrics, false, false);
        }
        self.placed = metrics.frame();
        if let Some(id) = self.surface.get() {
            self.handle.set_surface(id, Some(size), Some(margin));
        }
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

    /// The card takes the keyboard on the output it is on, and keeps it: Return and Escape are its own.
    fn wants_keyboard(&self) -> bool {
        true
    }
}

/// The backdrop of one output: draws and takes nothing.
pub struct BackdropContent {
    inner: EmbedContent,
    size: Shared<(u32, u32)>,
}

impl BackdropContent {
    pub fn new(core: &Rc<RefCell<Core>>, attach: &Attach) -> Self {
        let backdrop = core.borrow().backdrop.clone();
        let (width, height) = (attach.output.width, attach.output.height);
        let size = Shared::new((width as u32, height as u32));
        let mut inner = ui::backdrop_for(
            &backdrop,
            &size,
            (width as f32, height as f32),
            attach.output.scale,
        );
        inner.attached(attach);
        Self { inner, size }
    }
}

impl Content for BackdropContent {
    fn resize(&mut self, width: f64, height: f64, scale: f64, caps: &Caps) {
        self.size.set((width as u32, height as u32));
        self.inner
            .set_reduced_motion(caps.reduced_motion || !caps.program);
        self.inner.resize(width, height, scale, caps);
    }

    fn input(&mut self, _: &Input) {}

    fn tick(&mut self, now: Instant) {
        self.inner.tick(now);
    }

    fn next_frame_due(&self) -> Option<Instant> {
        self.inner.next_frame_due()
    }

    fn render(&mut self, frame: &mut Frame) -> Damage {
        self.inner.render(frame)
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
}
