//! What each surface of the sidebar draws and hears.
//!
//! The panel is a bingux-ui root; the controller is stepped from its turns (a surface that is hidden still has its turn, so the
//! slide and the gesture's timers run). The sensor and the grab surface draw nothing and hand the pointer to the controller.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

use bingux_shell_host::embed::EmbedContent;
use bingux_shell_host::{
    Caps, Content, Cursor, Damage, Frame, Input, Modifiers, OutputInfo, Rect, Waker,
};

use crate::core::{Core, Part};

/// The panel's root with the controller's turns.
pub struct PanelContent {
    inner: EmbedContent,
    core: Rc<RefCell<Core>>,
    /// The renderer draws no blur: known from the first size.
    flat: bool,
}

impl PanelContent {
    pub fn new(inner: EmbedContent, core: Rc<RefCell<Core>>) -> Self {
        Self {
            inner,
            core,
            flat: false,
        }
    }
}

/// The accent a root with `appearance` draws in, as the shell shows it.
fn accent_of(appearance: &bingux_ui::embed::Appearance) -> [u8; 3] {
    let name = bingux_ui::theme::accent_named(&appearance.accent).unwrap_or("blue");
    let tokens =
        bingux_ui::theme::Tokens::new(name, appearance.scheme, appearance.reduced_motion).desktop();
    let colour = bingux_ui::style::DeskPaint::Accent.color(&tokens);
    [colour.r(), colour.g(), colour.b()]
}

/// Whether `input` is Ctrl+Shift+F12, the key that closes the panel while it has the keyboard (`:900-904`).
fn closes(input: &Input) -> bool {
    matches!(
        input,
        Input::Key {
            key,
            pressed: true,
            modifiers: Modifiers { ctrl: true, shift: true, .. },
            ..
        } if key == "F12"
    )
}

impl Content for PanelContent {
    fn resize(&mut self, width: f64, height: f64, scale: f64, caps: &Caps) {
        let flat = !caps.program;
        if flat != self.flat {
            self.flat = flat;
            if let Ok(mut core) = self.core.try_borrow_mut() {
                core.set_flat(flat, Instant::now());
            }
        }
        self.inner.resize(width, height, scale, caps);
    }

    fn input(&mut self, input: &Input) {
        let now = Instant::now();
        if let Input::Key {
            key,
            pressed: true,
            modifiers,
            ..
        } = input
            && let Ok(mut core) = self.core.try_borrow_mut()
        {
            let held = |on: bool, name: &str| {
                if on {
                    format!("+{name}")
                } else {
                    String::new()
                }
            };
            core.note_key(format!(
                "{key}{}{}",
                held(modifiers.ctrl, "ctrl"),
                held(modifiers.shift, "shift")
            ));
        }
        if closes(input) {
            if let Ok(mut core) = self.core.try_borrow_mut() {
                core.hide(now);
            }
            return;
        }
        // While a full-screen selector has the input, the panel is not there.
        if self.core.try_borrow().is_ok_and(|core| core.suspended) {
            return;
        }
        self.inner.input(input);
    }

    fn tick(&mut self, now: Instant) {
        // The panel's tree follows the desktop's accent by itself; the pill and the joins are painted here, so they are told.
        self.inner.tick(now);
        let accent = self.inner.appearance().map(accent_of);
        if let Ok(mut core) = self.core.try_borrow_mut() {
            if let Some(accent) = accent {
                core.set_accent(accent);
            }
            core.advance(now);
        }
    }

    fn next_frame_due(&self) -> Option<Instant> {
        let own = self.inner.next_frame_due();
        let controller = self
            .core
            .try_borrow()
            .ok()
            .and_then(|core| core.next_due(Instant::now()));
        match (own, controller) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    fn render(&mut self, frame: &mut Frame) -> Damage {
        self.inner.render(frame)
    }

    fn cursor(&self) -> Cursor {
        self.inner.cursor()
    }

    fn label(&self) -> String {
        "Sidebar".to_owned()
    }

    fn output_changed(&mut self, output: &OutputInfo) {
        if let Ok(mut core) = self.core.try_borrow_mut() {
            core.output(
                &output.connector,
                output_rect(output),
                self.flat,
                Instant::now(),
            );
        }
        self.inner.output_changed(output);
    }

    fn attached(&mut self, attach: &bingux_shell_host::Attach) {
        self.inner.attached(attach);
    }

    fn motion_ended(&mut self, property: &str, completed: bool) {
        self.inner.motion_ended(property, completed);
    }

    fn set_waker(&mut self, waker: Waker) {
        self.inner.set_waker(waker);
    }

    fn wants_keyboard(&self) -> bool {
        self.core
            .try_borrow()
            .is_ok_and(|core| core.wants_keyboard())
            || self.inner.wants_keyboard()
    }
}

/// A surface that draws nothing and gives the controller the pointer: the edge sensor and the pill's grab strip.
pub struct PointerContent {
    core: Rc<RefCell<Core>>,
    part: Part,
}

impl PointerContent {
    pub fn new(core: Rc<RefCell<Core>>, part: Part) -> Self {
        Self { core, part }
    }
}

impl Content for PointerContent {
    fn resize(&mut self, _width: f64, _height: f64, _scale: f64, _caps: &Caps) {}

    fn input(&mut self, input: &Input) {
        if let Ok(mut core) = self.core.try_borrow_mut() {
            core.pointer(self.part, input, Instant::now());
        }
    }

    fn next_frame_due(&self) -> Option<Instant> {
        None
    }

    fn render(&mut self, _frame: &mut Frame) -> Damage {
        Damage::none()
    }

    fn cursor(&self) -> Cursor {
        Cursor::Default
    }
}

/// The output's rectangle in global pixels.
pub fn output_rect(output: &OutputInfo) -> Rect {
    Rect::new(output.x, output.y, output.width, output.height)
}
