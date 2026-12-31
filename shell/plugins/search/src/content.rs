//! The card's content: the bingux-ui root of [`crate::ui`] with the model's keys and pointer in front of it.
//!
//! The keys a launcher takes (arrows, Tab, Return, Escape, Right at the end of the text) and the pointer over the list belong
//! to the model, which knows the rows' heights and the scroll offset. The content reads each event first: what the model takes
//! it keeps, and everything else goes on to the root, where the text field edits, the caret moves and the buttons press.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use bingux_shell_host::embed::{EmbedContent, EmbedPopups};
use bingux_shell_host::{
    Attach, Button, Caps, Content, Cursor, Damage, Frame, Input, Look, Modifiers, Waker,
};
use bingux_ui::embed::Appearance;

use crate::core::{Core, ZOOM_WHEEL};
use crate::early::Early;
use crate::look;
use crate::model::Key;
use crate::preview_card::PaneData;
use crate::ui::{self, Bus, Msg};
use bingux_ui::access::{self, Access};
use bingux_ui::desktop::RowIcon;
use bingux_ui::embed::Shared;

/// The zoom steps of a compositor scroll axis value over the card with Ctrl held (the axis is positive down; zooming in is
/// the wheel turned away from the person).
fn zoom_steps(axis: f64) -> f64 {
    ZOOM_WHEEL.units_for_notches(-bingux_shell_host::content::notches(axis))
}

/// The keys of the card, from what the host says a key is.
fn card_key(key: &str, modifiers: Modifiers) -> Option<Key> {
    match key {
        "Up" => Some(Key::Up),
        "Down" => Some(Key::Down),
        "Tab" if modifiers.shift => Some(Key::Back),
        "Tab" => Some(Key::Tab),
        "ISO_Left_Tab" => Some(Key::Back),
        "Return" | "KP_Enter" => Some(Key::Return),
        "Escape" => Some(Key::Escape),
        "Left" if !modifiers.ctrl && !modifiers.alt => Some(Key::Left),
        "Right" if !modifiers.ctrl && !modifiers.alt => Some(Key::Right),
        "l" | "L" if modifiers.ctrl => Some(Key::SelectAll),
        "Menu" => Some(Key::Menu),
        "F10" if modifiers.shift => Some(Key::Menu),
        _ => None,
    }
}

/// A popup draws with the tokens of the root that opened it, and a root takes its transparency from the process's preferences: a
/// renderer that cannot blur asks for opaque surfaces before the first root exists (the card's own, which the menu reads), as the
/// wallpaper's menus do.
pub fn opaque_when_flat(caps: &Caps) {
    if !caps.program {
        let current = Access::current();
        access::set(Access {
            reduce_transparency: true,
            ..current
        });
    }
}

/// The popups a content opens itself (the application menu, the table chooser of a database): the host's popup backend, bound to
/// the content's node once the host has said where that is.
#[derive(Default)]
struct Popups {
    attach: Option<Attach>,
    backend: Option<EmbedPopups>,
}

impl Popups {
    fn attached(&mut self, attach: &Attach) {
        self.attach = Some(attach.clone());
    }

    /// Makes the backend, once, on the first resize after the host said where the node is, and gives the root's popups to it.
    fn install(&mut self, inner: &mut EmbedContent, caps: &Caps) {
        if self.backend.is_some() {
            return;
        }
        let Some(attach) = &self.attach else {
            return;
        };
        let motion = look::menu_motion(&Appearance::default(), caps);
        opaque_when_flat(caps);
        let popups = EmbedPopups::new(
            attach.handle.clone(),
            bingux_shell_host::embed::menu_look,
            motion,
        );
        popups.bind(inner.id(), attach);
        inner.root_mut().set_popup_backend(Rc::new(popups.clone()));
        self.backend = Some(popups);
    }

    /// Whether a popup is up: the keys and the pointer are its, through the root.
    fn up(&self) -> bool {
        self.backend
            .as_ref()
            .is_some_and(|popups| popups.open_count() > 0)
    }

    /// Tells the backend where the content's node is now.
    fn rebind(&mut self, inner: &EmbedContent, origin: Option<(f64, f64)>) {
        if let (Some(attach), Some(popups), Some(origin)) =
            (&mut self.attach, &self.backend, origin)
        {
            attach.origin = origin;
            popups.bind(inner.id(), attach);
        }
    }
}

/// The card.
pub struct CardContent {
    inner: EmbedContent,
    core: Rc<RefCell<Core>>,
    /// The keys the model took when they went down, so their releases are not given to the root.
    held: Vec<String>,
    /// Whether Control was down at the last key: the host's scroll events carry no modifiers.
    ctrl: bool,
    /// The application menu opens through these.
    popups: Popups,
    /// The keys typed before the card had the keyboard, which it types first ([`Early`]).
    early: Arc<Early>,
}

impl CardContent {
    pub fn new(core: Rc<RefCell<Core>>, size: (f64, f64), scale: f64) -> Self {
        let (view, edit, menu, flat, bus, early) = {
            let core = core.borrow();
            (
                core.view.clone(),
                core.edit.clone(),
                core.menu.clone(),
                core.flat.clone(),
                core.bus.clone(),
                Arc::clone(&core.early),
            )
        };
        let width = size.0 as f32;
        let mut inner = EmbedContent::new(
            move || {
                ui::root(
                    view.clone(),
                    edit.clone(),
                    menu.clone(),
                    bus.clone(),
                    flat.clone(),
                    width,
                )
            },
            (size.0 as f32, size.1 as f32),
            scale,
            Appearance::default(),
        );
        inner.follow_look(look::card);
        Self {
            inner,
            core,
            held: Vec::new(),
            ctrl: false,
            popups: Popups::default(),
            early,
        }
    }
}

impl CardContent {
    /// Types the keys that were held for the card before it had the keyboard, in the order they came. Called ahead of every
    /// other input and turn, so a key the compositor sends once the card has the keyboard never overtakes one that was held.
    fn replay(&mut self) {
        for edge in self.early.take() {
            self.handle(&edge.input());
        }
    }

    /// One input of the card, once the keys held before it have been typed.
    fn handle(&mut self, input: &Input) {
        let now = Instant::now();
        // A key that comes before the next turn must find the menu as it is: a Menu right after the Escape that closed one.
        let up = self.popups.up();
        if let Ok(mut core) = self.core.try_borrow_mut() {
            core.set_menu_open(up);
        }
        if up {
            // The menu's popup holds the seat's focus and sends its keys here: the root hands them to the menu, and a press that
            // is not on it dismisses it.
            self.inner.input(input);
            return;
        }
        match input {
            Input::Key {
                key,
                pressed,
                modifiers,
                ..
            } => {
                self.ctrl = modifiers.ctrl;
                if *pressed && modifiers.ctrl && key == "0" {
                    if let Ok(core) = self.core.try_borrow() {
                        core.bus.push(Msg::ResetZoom);
                    }
                    return;
                }
                if !*pressed {
                    if let Some(at) = self.held.iter().position(|held| held == key) {
                        self.held.remove(at);
                        return;
                    }
                } else if let Some(card) = card_key(key, *modifiers) {
                    let taken = self
                        .core
                        .try_borrow_mut()
                        .is_ok_and(|mut core| core.key(card, now));
                    if taken {
                        if !self.held.contains(key) {
                            self.held.push(key.clone());
                        }
                        return;
                    }
                }
            }
            Input::PointerMove { x, y } | Input::PointerEnter { x, y } => {
                if let Ok(mut core) = self.core.try_borrow_mut() {
                    core.pointer_moved((*x, *y), now);
                }
            }
            Input::PointerLeave => {
                if let Ok(mut core) = self.core.try_borrow_mut() {
                    core.model.pointer_left();
                }
            }
            Input::PointerButton {
                x,
                y,
                button,
                pressed: true,
            } => {
                let over_list = self
                    .core
                    .try_borrow()
                    .is_ok_and(|core| core.over_list((*x, *y)));
                if over_list {
                    let secondary = matches!(button, Button::Right);
                    if matches!(button, Button::Left | Button::Right)
                        && let Ok(mut core) = self.core.try_borrow_mut()
                    {
                        core.clicked((*x, *y), secondary, now);
                    }
                    return;
                }
            }
            Input::PointerButton {
                x,
                y,
                pressed: false,
                ..
            } => {
                let over_list = self
                    .core
                    .try_borrow()
                    .is_ok_and(|core| core.over_list((*x, *y)));
                if over_list {
                    return;
                }
            }
            Input::Scroll { dy, .. } if self.ctrl => {
                if let Ok(core) = self.core.try_borrow() {
                    core.bus.push(Msg::Zoom(zoom_steps(*dy)));
                }
                return;
            }
            Input::Scroll { x, y, dy, .. } => {
                let over_list = self
                    .core
                    .try_borrow()
                    .is_ok_and(|core| core.over_list((*x, *y)));
                if over_list {
                    if let Ok(mut core) = self.core.try_borrow_mut() {
                        core.wheel_at((*x, *y), bingux_shell_host::content::notches(*dy), now);
                    }
                    return;
                }
            }
            _ => {}
        }
        self.inner.input(input);
    }

    /// The look of the card's node now, for its popup's spec. The content keeps the node in it afterwards.
    pub fn look(&mut self, caps: &Caps) -> Look {
        self.inner.look(caps)
    }
}

impl Content for CardContent {
    fn resize(&mut self, width: f64, height: f64, scale: f64, caps: &Caps) {
        if let Ok(core) = self.core.try_borrow() {
            core.flat.set(!caps.program);
        }
        self.popups.install(&mut self.inner, caps);
        self.inner.resize(width, height, scale, caps);
    }

    fn attached(&mut self, attach: &Attach) {
        self.popups.attached(attach);
        self.inner.attached(attach);
    }

    fn input(&mut self, input: &Input) {
        self.replay();
        self.handle(input);
    }

    fn tick(&mut self, now: Instant) {
        self.replay();
        let origin = self
            .core
            .try_borrow()
            .ok()
            .and_then(|core| core.card_origin());
        self.popups.rebind(&self.inner, origin);
        let up = self.popups.up();
        if let Ok(mut core) = self.core.try_borrow_mut() {
            core.set_menu_open(up);
            core.pump(now);
        }
        self.inner.tick(now);
    }

    fn next_frame_due(&self) -> Option<Instant> {
        let due = self.core.try_borrow().ok().and_then(|core| core.next_due());
        // Keys that were held for the card are typed at its next turn.
        let held = self.early.pending().then(Instant::now);
        [self.inner.next_frame_due(), due, held]
            .into_iter()
            .flatten()
            .min()
    }

    fn render(&mut self, frame: &mut Frame) -> Damage {
        self.inner.render(frame)
    }

    fn cursor(&self) -> Cursor {
        self.inner.cursor()
    }

    fn label(&self) -> String {
        crate::words::PLACEHOLDER.to_owned()
    }

    fn motion_ended(&mut self, property: &str, completed: bool) {
        self.inner.motion_ended(property, completed);
    }

    fn set_waker(&mut self, waker: Waker) {
        if let Ok(mut core) = self.core.try_borrow_mut() {
            core.set_waker(waker.clone());
        }
        self.inner.set_waker(waker);
    }

    fn wants_keyboard(&self) -> bool {
        true
    }
}

/// The preview pane's content: the pane's tree, with Ctrl and the wheel over it zooming.
pub struct PaneContent {
    inner: EmbedContent,
    core: Rc<RefCell<Core>>,
    bus: Bus,
    ctrl: bool,
    /// The table chooser of a database opens through these.
    popups: Popups,
}

impl PaneContent {
    pub fn new(
        core: Rc<RefCell<Core>>,
        data: Shared<PaneData>,
        bus: Bus,
        flat: Shared<bool>,
        size: (f64, f64),
        scale: f64,
    ) -> Self {
        let tree_bus = bus.clone();
        let tree_size = (size.0 as f32, size.1 as f32);
        let mut inner = EmbedContent::new(
            move || ui::pane_root(data.clone(), tree_bus.clone(), flat.clone(), tree_size),
            tree_size,
            scale,
            Appearance::default(),
        );
        inner.follow_look(look::card);
        Self {
            inner,
            core,
            bus,
            ctrl: false,
            popups: Popups::default(),
        }
    }
}

impl PaneContent {
    /// The look of the preview's node now, for its popup's spec. The content keeps the node in it afterwards.
    pub fn look(&mut self, caps: &Caps) -> Look {
        self.inner.look(caps)
    }
}

impl Content for PaneContent {
    fn resize(&mut self, width: f64, height: f64, scale: f64, caps: &Caps) {
        self.popups.install(&mut self.inner, caps);
        self.inner.resize(width, height, scale, caps);
    }

    fn attached(&mut self, attach: &Attach) {
        self.popups.attached(attach);
        self.inner.attached(attach);
    }

    fn input(&mut self, input: &Input) {
        if self.popups.up() {
            self.inner.input(input);
            return;
        }
        match input {
            Input::Key { modifiers, .. } => self.ctrl = modifiers.ctrl,
            Input::Scroll { dy, .. } if self.ctrl => {
                self.bus.push(Msg::Zoom(zoom_steps(*dy)));
                return;
            }
            _ => {}
        }
        self.inner.input(input);
    }

    fn tick(&mut self, now: Instant) {
        let origin = self
            .core
            .try_borrow()
            .ok()
            .and_then(|core| core.pane_origin());
        self.popups.rebind(&self.inner, origin);
        self.inner.tick(now);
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
        "Preview".to_owned()
    }

    fn motion_ended(&mut self, property: &str, completed: bool) {
        self.inner.motion_ended(property, completed);
    }

    fn set_waker(&mut self, waker: Waker) {
        self.inner.set_waker(waker);
    }
}

/// The launch effect's content: the icon of an activated row, growing away. It takes no input.
pub struct BurstContent {
    inner: EmbedContent,
}

impl BurstContent {
    pub fn new(icon: RowIcon, edge: f32, flat: Shared<bool>, scale: f64) -> Self {
        let side = bingux_ui::desktop::burst_edge(edge);
        let inner = EmbedContent::new(
            move || ui::burst_root(icon.clone(), edge, flat.clone()),
            (side, side),
            scale,
            Appearance::default(),
        );
        Self { inner }
    }
}

impl Content for BurstContent {
    fn resize(&mut self, width: f64, height: f64, scale: f64, caps: &Caps) {
        self.inner.resize(width, height, scale, caps);
    }

    fn input(&mut self, _input: &Input) {}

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

    fn set_waker(&mut self, waker: Waker) {
        self.inner.set_waker(waker);
    }
}
