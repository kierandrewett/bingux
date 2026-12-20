//! A bingux-ui root as the content of a surface, and bingux-ui's popups as the host's popups.
//!
//! [`EmbedContent`] implements [`Content`] over [`EmbedRoot`]: the host's input goes to the root (modifiers, key repeat,
//! scroll, touch, the cursor it asks for), its frames go into the surface's picture with the damage it reports, and its
//! wake-ups reach the host's [`Waker`]. [`EmbedPopups`] implements bingux-ui's [`PopupBackend`] on the host's popups: a menu
//! or dropdown that a root opens becomes a buffer node over the outside-click catcher, drawn by a second root. The opener
//! keeps the keyboard: the popup's node holds the seat's focus, and the keys it gets are sent to the opener's root.
//!
//! The popup's root is not built inside [`PopupBackend::open`], which runs inside a render: `open` queues a request and the
//! host builds the root in its next turn ([`Handle::open_popup_with`]).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Instant;

use bingux_ui::embed::{
    Appearance, EmbedRoot, KeyEvent, Modifiers as UiModifiers, OpenRequest, Parent, PointerButton,
    PopupBackend, PopupEvent, Rect as UiRect, ScrollPhase, ScrollUnit, Token, resolve_popup,
};

use crate::content::{
    Attach, Button, Content, Cursor, Damage, Frame, Input, Modifiers, TouchPhase,
};
use crate::look::{Caps, Look};
use crate::place::Rect;
use crate::shell::{Handle, Hooks, PopupId, PopupMotion, PopupSpec, Waker};
use crate::stage::{Nid, OutputInfo};

/// How many units of the compositor's scroll value are one wheel notch (libinput's 15 per click).
const SCROLL_PER_NOTCH: f64 = 15.0;

/// How long a new root is given to get its icons and fonts into frame one.
const SETTLE: std::time::Duration = std::time::Duration::from_millis(200);

/// The root hears the primary button only.
fn ui_button(button: Button) -> Option<PointerButton> {
    matches!(button, Button::Left).then_some(PointerButton::Left)
}

fn ui_modifiers(modifiers: Modifiers) -> UiModifiers {
    UiModifiers {
        shift: modifiers.shift,
        ctrl: modifiers.ctrl,
        alt: modifiers.alt,
        logo: modifiers.logo,
    }
}

fn host_cursor(name: &'static str) -> Cursor {
    match name {
        "default" => Cursor::Default,
        "pointer" => Cursor::Pointer,
        "text" => Cursor::Text,
        "grab" => Cursor::Grab,
        "grabbing" => Cursor::Grabbing,
        "not-allowed" => Cursor::NotAllowed,
        "move" => Cursor::Move,
        "ew-resize" => Cursor::EwResize,
        "ns-resize" => Cursor::NsResize,
        other => Cursor::Other(other),
    }
}

/// A bingux-ui root drawn into a surface's picture.
pub struct EmbedContent {
    root: EmbedRoot,
    /// What the root renders into when the host's picture is not exactly its buffer (a picture cut down to the tree's limits).
    scratch: Vec<u8>,
}

impl EmbedContent {
    /// A root of `app` at `size` logical pixels and `scale`. Reads the interface font the first time in a process, and waits
    /// a moment for what a first frame needs: call it at start-up, not in a frame.
    pub fn new<E: bingux_ui::embed::view::IntoElement>(
        app: impl Fn() -> E + 'static,
        size: (f32, f32),
        scale: f64,
        appearance: Appearance,
    ) -> Self {
        let mut root = EmbedRoot::new(app, size, scale, appearance);
        root.settle(SETTLE);
        Self::from_root(root)
    }

    /// A root that was made elsewhere (a popup's).
    pub fn from_root(root: EmbedRoot) -> Self {
        Self {
            root,
            scratch: Vec::new(),
        }
    }

    /// The root's id, which the popups it opens name it by ([`Parent::Window`]).
    pub fn id(&self) -> u64 {
        self.root.id()
    }

    /// The root, to install a popup backend on it.
    pub fn root_mut(&mut self) -> &mut EmbedRoot {
        &mut self.root
    }
}

impl Content for EmbedContent {
    fn resize(&mut self, width: f64, height: f64, scale: f64, _caps: &Caps) {
        self.root.resize((width as f32, height as f32));
        self.root.set_scale(scale);
    }

    fn input(&mut self, input: &Input) {
        match input {
            Input::PointerEnter { x, y } | Input::PointerMove { x, y } => {
                self.root.pointer_move(*x as f32, *y as f32);
            }
            Input::PointerLeave => self.root.leave(),
            Input::PointerButton {
                x,
                y,
                button,
                pressed,
            } => {
                let Some(button) = ui_button(*button) else {
                    return;
                };
                let (x, y) = (*x as f32, *y as f32);
                if *pressed {
                    self.root.pointer_down(x, y, button);
                } else {
                    self.root.pointer_up(x, y, button);
                }
            }
            Input::Scroll { x, y, dx, dy } => {
                // The compositor's axis is positive downward; the root's signs are a window's (winit's), positive upward.
                self.root.scroll(
                    *x as f32,
                    *y as f32,
                    -dx / SCROLL_PER_NOTCH,
                    -dy / SCROLL_PER_NOTCH,
                    ScrollUnit::Notches,
                    ScrollPhase::None,
                );
            }
            Input::Key {
                key,
                text,
                pressed,
                modifiers,
                ..
            } => {
                let event = if *pressed {
                    KeyEvent::down(key, text)
                } else {
                    KeyEvent::up(key)
                };
                self.root
                    .key(&event.with_modifiers(ui_modifiers(*modifiers)));
            }
            Input::Touch { phase, id, x, y } => {
                let (x, y) = (*x as f32, *y as f32);
                match phase {
                    TouchPhase::Down => self.root.touch_down(*id, x, y),
                    TouchPhase::Move => self.root.touch_move(*id, x, y),
                    TouchPhase::Up => self.root.touch_up(*id, x, y),
                    TouchPhase::Cancel => self.root.touch_cancel(*id, x, y),
                }
            }
        }
    }

    fn tick(&mut self, now: Instant) {
        self.root.tick(now);
    }

    fn next_frame_due(&self) -> Option<Instant> {
        self.root.next_frame_due()
    }

    fn render(&mut self, frame: &mut Frame) -> Damage {
        let (width, height) = self.root.pixel_size();
        let damage = if (width, height) == (frame.width(), frame.height()) {
            self.root.render(frame.rows_mut())
        } else {
            // The host cut the picture down to the tree's limits, or rounds a fractional size another way: paint the root's
            // own buffer and copy what fits.
            self.scratch.resize(self.root.pixel_buffer_len(), 0);
            let damage = self.root.render(&mut self.scratch);
            let columns = width.min(frame.width()) as usize * 4;
            for row in 0..height.min(frame.height()) as usize {
                let from = row * width as usize * 4;
                let to = row * frame.width() as usize * 4;
                frame.rows_mut()[to..to + columns]
                    .copy_from_slice(&self.scratch[from..from + columns]);
            }
            damage
        };
        Damage(damage.rects().to_vec())
    }

    fn cursor(&self) -> Cursor {
        host_cursor(self.root.cursor().name)
    }

    fn set_waker(&mut self, waker: Waker) {
        self.root.set_waker(move || waker.wake());
    }

    fn wants_keyboard(&self) -> bool {
        self.root.wants_keyboard()
    }
}

/// Where a root is, for the popups it opens.
struct RootInfo {
    node: Nid,
    origin: (f64, f64),
    output: OutputInfo,
}

/// A popup the backend has been asked for.
struct PopupInfo {
    id: PopupId,
    /// The root it grows from (through any popups between).
    root: u64,
    /// Its card, in global logical pixels, once the host has placed it.
    rect: Rect,
}

/// Decorates the content of a popup before the host takes it.
type Wrap = Box<dyn Fn(Box<dyn Content>) -> Box<dyn Content>>;

/// How a backend keeps its popups on the output: the room it leaves clear at each edge, and whether a popup that does not fit on
/// the side it asked for goes to the other side of what it opens from (the default) or only slides along the edge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    /// The room kept clear at the top, right, bottom and left of the output, in logical pixels.
    pub safe: [f32; 4],
    /// Whether a popup flips to the opposite side before it slides.
    pub flip: bool,
}

impl Default for Placement {
    fn default() -> Self {
        Self {
            safe: [0.0; 4],
            flip: true,
        }
    }
}

struct Inner {
    handle: Handle,
    look: Look,
    motion: Option<PopupMotion>,
    roots: RefCell<HashMap<u64, RootInfo>>,
    popups: RefCell<HashMap<Token, PopupInfo>>,
    next: Cell<Token>,
    placement: Cell<Placement>,
    /// Decorates the content of each popup the backend makes (a probe, for example).
    wrap: RefCell<Option<Wrap>>,
}

/// bingux-ui's [`PopupBackend`] over the host's popups. Install one `Rc<EmbedPopups>` on every root of a surface
/// ([`EmbedRoot::set_popup_backend`]) and [`bind`](Self::bind) each root to its node.
#[derive(Clone)]
pub struct EmbedPopups {
    inner: Rc<Inner>,
}

impl EmbedPopups {
    /// A backend whose popups have `look` (their corners, shadow, border and blur are node effects: the buffers are tight)
    /// and move as `motion` says.
    pub fn new(handle: Handle, look: Look, motion: Option<PopupMotion>) -> Self {
        Self {
            inner: Rc::new(Inner {
                handle,
                look,
                motion,
                roots: RefCell::default(),
                popups: RefCell::default(),
                next: Cell::new(1),
                wrap: RefCell::new(None),
                placement: Cell::new(Placement::default()),
            }),
        }
    }

    /// Makes `wrap` decorate the content of each popup this backend makes.
    pub fn set_wrap(&self, wrap: impl Fn(Box<dyn Content>) -> Box<dyn Content> + 'static) {
        *self.inner.wrap.borrow_mut() = Some(Box::new(wrap));
    }

    /// Keeps this backend's popups inside `placement`'s safe room, and flips them or not as it says.
    pub fn set_placement(&self, placement: Placement) {
        self.inner.placement.set(placement);
    }

    /// Says where the root `root_id` (of an [`EmbedContent`]) is: the node it draws in, and the output.
    pub fn bind(&self, root_id: u64, attach: &Attach) {
        self.inner.roots.borrow_mut().insert(
            root_id,
            RootInfo {
                node: attach.node,
                origin: attach.origin,
                output: attach.output.clone(),
            },
        );
    }

    /// Forgets a root that is gone.
    pub fn unbind(&self, root_id: u64) {
        self.inner.roots.borrow_mut().remove(&root_id);
    }

    /// The popups asked for and not closed, for the tests.
    pub fn open_count(&self) -> usize {
        self.inner.popups.borrow().len()
    }
}

impl Inner {
    /// Makes the spec and the content of the popup `token` asked for, in the host's turn.
    fn build(&self, token: Token, request: OpenRequest) -> Option<(PopupSpec, Box<dyn Content>)> {
        let notify = request.notifier();
        let parent = request.parent();
        let (root_id, origin, parent_popup) = match parent {
            Parent::Window(id) => {
                let roots = self.roots.borrow();
                let info = roots.get(&id)?;
                (id, info.origin, None)
            }
            Parent::Popup(parent_token) => {
                let popups = self.popups.borrow();
                let info = popups.get(&parent_token)?;
                (info.root, (info.rect.x, info.rect.y), Some(info.id))
            }
        };
        let (node, output) = {
            let roots = self.roots.borrow();
            let info = roots.get(&root_id)?;
            (info.node, info.output.clone())
        };
        let placement = self.placement.get();
        let [top, right, bottom, left] = placement.safe;
        let bounds = UiRect {
            x: output.x as f32 + left,
            y: output.y as f32 + top,
            width: (output.width as f32 - left - right).max(0.0),
            height: (output.height as f32 - top - bottom).max(0.0),
        };
        let mut asked = *request.placement();
        if !placement.flip {
            asked.adjust.flip_x = false;
            asked.adjust.flip_y = false;
        }
        let card = resolve_popup(&asked, (origin.0 as f32, origin.1 as f32), bounds);
        let rect = Rect::new(
            f64::from(card.x),
            f64::from(card.y),
            f64::from(card.width),
            f64::from(card.height),
        );
        if let Some(info) = self.popups.borrow_mut().get_mut(&token) {
            info.rect = rect;
        }
        let root = EmbedRoot::popup(&request, token, output.scale);
        let mut spec = PopupSpec::new("bingux-popup", Rect::default(), (rect.width, rect.height));
        spec.rect = Some(rect);
        spec.look = self.look.clone();
        spec.motion = self.motion;
        // The opener handles Escape and everything else: it keeps the keyboard and closes the menu through the backend.
        spec.close_on_escape = false;
        spec.keyboard = true;
        spec.parent = parent_popup;
        spec.key_target = Some(node);
        spec.hooks = Hooks {
            on_open: Some(Rc::new({
                let notify = Rc::clone(&notify);
                move || notify(PopupEvent::Ready)
            })),
            on_dismiss: Some(Rc::new(move || notify(PopupEvent::Dismissed))),
        };
        let mut content: Box<dyn Content> = Box::new(EmbedContent::from_root(root));
        if let Some(wrap) = self.wrap.borrow().as_ref() {
            content = wrap(content);
        }
        Some((spec, content))
    }
}

impl PopupBackend for EmbedPopups {
    fn available(&self) -> bool {
        true
    }

    fn gutter(&self) -> f32 {
        0.0
    }

    fn open(&self, request: OpenRequest) -> Token {
        let inner = Rc::clone(&self.inner);
        let token = inner.next.get();
        inner.next.set(token + 1);
        let root = match request.parent() {
            Parent::Window(id) => id,
            Parent::Popup(parent) => inner
                .popups
                .borrow()
                .get(&parent)
                .map_or(0, |info| info.root),
        };
        let request = Rc::new(RefCell::new(Some(request)));
        let building = Rc::clone(&inner);
        let id = inner.handle.open_popup_with(move || {
            let request = request.borrow_mut().take()?;
            let notify = request.notifier();
            let made = building.build(token, request);
            if made.is_none() {
                notify(PopupEvent::Refused);
                building.popups.borrow_mut().remove(&token);
            }
            made
        });
        inner.popups.borrow_mut().insert(
            token,
            PopupInfo {
                id,
                root,
                rect: Rect::default(),
            },
        );
        token
    }

    fn resize(&self, token: Token, size: (f32, f32)) {
        let id = {
            let mut popups = self.inner.popups.borrow_mut();
            let Some(info) = popups.get_mut(&token) else {
                return;
            };
            info.rect.width = f64::from(size.0);
            info.rect.height = f64::from(size.1);
            info.id
        };
        self.inner
            .handle
            .resize_popup(id, (f64::from(size.0), f64::from(size.1)));
    }

    fn close(&self, token: Token) {
        let info = self.inner.popups.borrow_mut().remove(&token);
        if let Some(info) = info {
            self.inner.handle.close_popup(info.id);
        }
    }
}
