//! The card's content: the bingux-ui root of [`crate::ui`] on a node of its own, which takes the keyboard.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

use bingux_shell_host::embed::EmbedContent;
use bingux_shell_host::{
    Attach, Border, Caps, Content, Cursor, Damage, Frame, Handle, Input, Look, Margin, OutputInfo,
    Rgba, Size, SurfaceId, Waker,
};
use bingux_ui::desktop::KioskMetrics;
use bingux_ui::embed::Appearance;

use crate::core::Core;
use crate::ui;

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

/// The card of a display of `output`'s size: where it is and how big.
pub fn place(output: &OutputInfo, bar: f64) -> (KioskMetrics, Size, Margin) {
    let metrics = KioskMetrics::wide((output.width as f32, output.height as f32), bar as f32);
    let (width, height) = metrics.frame();
    let (x, y) = metrics.origin();
    (
        metrics,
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
    surface: Rc<std::cell::Cell<Option<SurfaceId>>>,
    bar: f64,
}

impl CardContent {
    pub fn new(
        core: Rc<RefCell<Core>>,
        attach: &Attach,
        surface: Rc<std::cell::Cell<Option<SurfaceId>>>,
        bar: f64,
    ) -> Self {
        let (view, bus) = {
            let core = core.borrow();
            (core.view.clone(), core.bus.clone())
        };
        let (metrics, size, margin) = place(&attach.output, bar);
        core.borrow_mut().set_look(metrics, false);
        let frame = metrics.frame();
        let mut inner = ui::content_for(&view, &bus, frame, attach.output.scale);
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
            bar,
        }
    }
}

impl Content for CardContent {
    fn resize(&mut self, width: f64, height: f64, scale: f64, caps: &Caps) {
        if let Ok(mut core) = self.core.try_borrow_mut() {
            let metrics = core.metrics();
            core.set_look(metrics, !caps.program);
        }
        // A flat renderer is reduced motion too, as `Theme.reducedMotion` has it.
        self.inner
            .set_reduced_motion(caps.reduced_motion || !caps.program);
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
        // the last key a person typed is in the wizard (and the button it enables is on the card) before the turn ends.
        if pump(&self.core) {
            self.inner.tick(now);
        }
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
            .map(|core| core.wizard().chrome().title)
            .unwrap_or_default()
    }

    fn output_changed(&mut self, output: &OutputInfo) {
        let (metrics, size, margin) = place(output, self.bar);
        if let Ok(mut core) = self.core.try_borrow_mut() {
            core.set_look(metrics, false);
        }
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

    /// The wizard takes the keyboard on the output it is on, and keeps it: Return and Escape are its own.
    fn wants_keyboard(&self) -> bool {
        true
    }
}

/// A surface that draws nothing and takes nothing: the node that carries the scrim as its background effect.
pub struct Nothing;

impl Content for Nothing {
    fn resize(&mut self, _: f64, _: f64, _: f64, _: &Caps) {}

    fn input(&mut self, _: &Input) {}

    fn next_frame_due(&self) -> Option<Instant> {
        None
    }

    fn render(&mut self, _: &mut Frame) -> Damage {
        Damage::none()
    }
}
