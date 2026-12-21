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
use std::ops::{Deref, DerefMut};
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use bingux_ui::embed::{
    Appearance, EmbedRoot, Insets, KeyEvent, Modifiers as UiModifiers, OpenRequest, Parent,
    PointerButton, PopupBackend, PopupEvent, PopupRequest, Rect as UiRect, ScrollPhase, ScrollUnit,
    Token, resolve_popup,
};

use crate::content::{
    Attach, Button, Content, Cursor, Damage, Frame, Input, Modifiers, TouchPhase,
};
use crate::blur::Blur;
use crate::look::{Border, Caps, Look, Shadow};
use crate::place::Rect;
use crate::shell::{Handle, Hooks, PopupId, PopupMotion, PopupSpec, Waker};
use crate::stage::{Nid, OutputInfo, Rgba};

/// How many units of the compositor's scroll value are one wheel notch (libinput's 15 per click).
const SCROLL_PER_NOTCH: f64 = 15.0;

/// How long a new root is given to get its icons and fonts into frame one.
const SETTLE: std::time::Duration = std::time::Duration::from_millis(200);

/// How long a popup root is kept after its menu closed, for the next time the menu opens.
const KEEP: Duration = Duration::from_secs(60);

/// How many popup roots are kept at most (one per menu that was opened lately).
const KEEP_AT_MOST: usize = 4;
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

/// The look a card of `chrome` has as node effects: its corner radius, the inner outline over the backdrop, the black stroke
/// outside it, the shadow layers and the blur, each only when the chrome has it (a flat chrome has no shadow and no blur). The
/// buffer stays tight to the card and the tree paints only the fill, as [`ChromeDraw::Host`] says.
///
/// [`ChromeDraw::Host`]: bingux_ui::desktop::ChromeDraw::Host
pub fn chrome_look(chrome: &bingux_ui::desktop::PopupChrome) -> Look {
    let colour = |c: [u8; 4]| Rgba::new(c[0], c[1], c[2], c[3]);
    let mut borders = vec![Border {
        width: 1.0,
        offset: 0.0,
        colour: colour(chrome.outline),
        inset: true,
    }];
    if chrome.outer_outline[3] > 0 {
        borders.push(Border {
            width: 1.0,
            offset: 0.0,
            colour: colour(chrome.outer_outline),
            inset: false,
        });
    }
    Look {
        radius: f64::from(chrome.radius),
        background: None,
        shadows: chrome
            .shadows
            .iter()
            .map(|layer| Shadow {
                offset_x: f64::from(layer.x),
                offset_y: f64::from(layer.y),
                blur: f64::from(layer.blur),
                spread: f64::from(layer.spread),
                colour: Rgba::new(0, 0, 0, (layer.opacity * 255.0).round() as u8),
                inset: false,
            })
            .collect(),
        borders,
        blur: chrome.blur.then(Blur::default),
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

/// The root of an [`EmbedContent`], which gives it up when the content is dropped (to the pool of popup roots).
struct Held(Option<EmbedRoot>);

impl Deref for Held {
    type Target = EmbedRoot;

    fn deref(&self) -> &EmbedRoot {
        self.0
            .as_ref()
            .expect("a content holds its root until it is dropped")
    }
}

impl DerefMut for Held {
    fn deref_mut(&mut self) -> &mut EmbedRoot {
        self.0
            .as_mut()
            .expect("a content holds its root until it is dropped")
    }
}

/// A bingux-ui root drawn into a surface's picture.
pub struct EmbedContent {
    root: Held,
    /// What the root renders into when the host's picture is not exactly its buffer (a picture cut down to the tree's limits).
    scratch: Vec<u8>,
    /// Where a popup's root goes when the popup is closed, to be shown again at the next open of its menu.
    pool: Weak<Inner>,
    /// What the root painted last, kept with a popup root that is kept (a popup content only).
    painted: Vec<u8>,
    /// What a kept root painted when it was kept: its first frame is this again if the tree shows the same.
    restore: Option<Vec<u8>>,
    /// The backend whose pool this content keeps tidy (a surface's content: it is ticked when a kept root has idled too long).
    popups: Option<EmbedPopups>,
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
            root: Held(Some(root)),
            scratch: Vec::new(),
            pool: Weak::new(),
            painted: Vec::new(),
            restore: None,
            popups: None,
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

    /// Makes this content drop the roots `popups` kept for menus that have not opened in a while: it asks to be ticked
    /// when the oldest has idled that long, and drops it then.
    pub fn tidy(&mut self, popups: &EmbedPopups) {
        self.popups = Some(popups.clone());
    }
}

impl Drop for EmbedContent {
    fn drop(&mut self) {
        if let (Some(root), Some(inner)) = (self.root.0.take(), self.pool.upgrade()) {
            inner.keep(root, std::mem::take(&mut self.painted), Instant::now());
        }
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
        if let Some(popups) = &self.popups {
            popups.inner.prune(now);
        }
    }

    fn next_frame_due(&self) -> Option<Instant> {
        let root = self.root.next_frame_due();
        let prune = self
            .popups
            .as_ref()
            .and_then(|popups| popups.inner.next_prune());
        match (root, prune) {
            (Some(root), Some(prune)) => Some(root.min(prune)),
            (root, prune) => root.or(prune),
        }
    }

    fn render(&mut self, frame: &mut Frame) -> Damage {
        let (width, height) = self.root.pixel_size();
        let fits = (width, height) == (frame.width(), frame.height());
        if let Some(saved) = self.restore.take()
            && fits
            && let Some(damage) = self.root.restore_frame(frame.rows_mut(), &saved)
        {
            self.painted = saved;
            return Damage(damage.rects().to_vec());
        }
        let damage = if fits {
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
        if fits && self.pool.strong_count() > 0 && !damage.is_empty() {
            self.painted.clear();
            self.painted.extend_from_slice(frame.rows());
        }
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

/// The card of a popup that asked for the place `asked` from a root whose top left corner is at `origin`, on `output`.
///
/// The card keeps clear of what the request says (`keep_clear`: a menu of the bar or the desktop asks for the bar's and the dock's
/// room) and of `placement.safe`, whichever is larger at each edge, counted once. A flip tests the output's own edge, as
/// `ShellPopup.qml` does, and what is then still out of the kept room is slid in; a backend that does not flip never flips.
fn place_card(placement: Placement, asked: &PopupRequest, origin: (f32, f32), output: UiRect) -> UiRect {
    let [top, right, bottom, left] = placement.safe;
    let mut asked = *asked;
    asked.keep_clear = Insets {
        left: asked.keep_clear.left.max(left),
        top: asked.keep_clear.top.max(top),
        right: asked.keep_clear.right.max(right),
        bottom: asked.keep_clear.bottom.max(bottom),
    };
    if !placement.flip {
        asked.adjust.flip_x = false;
        asked.adjust.flip_y = false;
    }
    resolve_popup(&asked, origin, output)
}

/// The root of a popup that closed, with when it did.
struct Kept {
    root: EmbedRoot,
    /// What it painted last.
    pixels: Vec<u8>,
    since: Instant,
}

/// Whether the machine is short of memory: the kernel's pressure stall information says tasks wait for it. A kept root
/// is a luxury then.
fn memory_pressure() -> bool {
    std::fs::read_to_string("/proc/pressure/memory")
        .ok()
        .and_then(|text| {
            let some = text.lines().find(|line| line.starts_with("some "))?;
            let avg10 = some
                .split_whitespace()
                .find_map(|field| field.strip_prefix("avg10="))?;
            avg10.parse::<f64>().ok()
        })
        .is_some_and(|avg10| avg10 >= 5.0)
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
    /// The roots of popups that closed, in the order they closed: a menu that opens again takes its own back.
    pool: RefCell<Vec<Kept>>,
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
                pool: RefCell::default(),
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
    /// Keeps the root of a popup that closed, unless the machine is short of memory.
    fn keep(&self, root: EmbedRoot, pixels: Vec<u8>, now: Instant) {
        if memory_pressure() {
            self.pool.borrow_mut().clear();
            return;
        }
        let mut pool = self.pool.borrow_mut();
        pool.push(Kept {
            root,
            pixels,
            since: now,
        });
        if pool.len() > KEEP_AT_MOST {
            pool.remove(0);
        }
    }

    /// A kept root that can show `request`, pointed at it.
    fn take_kept(&self, request: &OpenRequest, token: Token) -> Option<(EmbedRoot, Vec<u8>)> {
        let mut pool = self.pool.borrow_mut();
        let at = pool
            .iter_mut()
            .position(|kept| kept.root.reopen_popup(request, token))?;
        let kept = pool.remove(at);
        Some((kept.root, kept.pixels))
    }

    /// Drops the roots that were kept longer than [`KEEP`], and all of them when memory is short.
    fn prune(&self, now: Instant) {
        let mut pool = self.pool.borrow_mut();
        if pool.is_empty() {
            return;
        }
        if memory_pressure() {
            pool.clear();
            return;
        }
        pool.retain(|kept| now.duration_since(kept.since) < KEEP);
    }

    /// When the oldest kept root is due to go.
    fn next_prune(&self) -> Option<Instant> {
        self.pool
            .borrow()
            .iter()
            .map(|kept| kept.since + KEEP)
            .min()
    }

    /// Makes the spec and the content of the popup `token` asked for, in the host's turn.
    fn build(
        self: &Rc<Self>,
        token: Token,
        request: OpenRequest,
    ) -> Option<(PopupSpec, Box<dyn Content>)> {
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
        let card = place_card(
            self.placement.get(),
            request.placement(),
            (origin.0 as f32, origin.1 as f32),
            UiRect {
                x: output.x as f32,
                y: output.y as f32,
                width: output.width as f32,
                height: output.height as f32,
            },
        );
        let rect = Rect::new(
            f64::from(card.x),
            f64::from(card.y),
            f64::from(card.width),
            f64::from(card.height),
        );
        if let Some(info) = self.popups.borrow_mut().get_mut(&token) {
            info.rect = rect;
        }
        let (root, restore) = match self.take_kept(&request, token) {
            Some((root, pixels)) => (root, Some(pixels)),
            None => (EmbedRoot::popup(&request, token, output.scale), None),
        };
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
        let mut popup = EmbedContent::from_root(root);
        popup.restore = restore;
        popup.pool = Rc::downgrade(self);
        let mut content: Box<dyn Content> = Box::new(popup);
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

#[cfg(test)]
mod tests {
    use bingux_ui::embed::{Adjust, Edge};

    use super::*;

    const OUTPUT: UiRect = UiRect {
        x: 0.0,
        y: 0.0,
        width: 1024.0,
        height: 768.0,
    };

    /// The room a shell with a bar on top and a dock below keeps: top, right, bottom, left.
    const SAFE: [f32; 4] = [40.0, 8.0, 112.0, 8.0];

    /// A menu at a point, as `DeskMenuAt::Point` asks for it: 1 px clear of the point on whichever side has room.
    fn menu_at(point: (f32, f32), keep_clear: Insets) -> PopupRequest {
        PopupRequest {
            anchor: UiRect {
                x: point.0 - 1.0,
                y: point.1 - 1.0,
                width: 2.0,
                height: 2.0,
            },
            edge: Edge::BottomRight,
            gravity: Edge::BottomRight,
            adjust: Adjust::ALL,
            size: (220.0, 275.0),
            keep_clear,
        }
    }

    const SAFE_ROOM: Insets = Insets {
        left: 8.0,
        top: 40.0,
        right: 8.0,
        bottom: 112.0,
    };

    #[test]
    fn a_card_under_the_bar_is_slid_to_the_bars_edge_once() {
        let placement = Placement {
            safe: SAFE,
            flip: true,
        };
        // The request asks for the same room as the backend: the room is not added twice.
        let card = place_card(placement, &menu_at((100.0, 14.0), SAFE_ROOM), (0.0, 0.0), OUTPUT);
        assert_eq!((card.x, card.y), (101.0, 40.0));
        let card = place_card(placement, &menu_at((2.0, 60.0), SAFE_ROOM), (0.0, 0.0), OUTPUT);
        assert_eq!((card.x, card.y), (8.0, 61.0), "the side room is kept once too");
    }

    #[test]
    fn a_request_that_keeps_nothing_clear_gets_the_backends_room() {
        let placement = Placement {
            safe: SAFE,
            flip: true,
        };
        let card = place_card(placement, &menu_at((100.0, 14.0), Insets::NONE), (0.0, 0.0), OUTPUT);
        assert_eq!((card.x, card.y), (101.0, 40.0));
    }

    #[test]
    fn a_request_that_keeps_more_clear_than_the_backend_keeps_its_own_room() {
        let placement = Placement {
            safe: [10.0, 0.0, 0.0, 0.0],
            flip: true,
        };
        let card = place_card(placement, &menu_at((100.0, 14.0), SAFE_ROOM), (0.0, 0.0), OUTPUT);
        assert_eq!(card.y, 40.0);
    }

    #[test]
    fn a_flip_tests_the_outputs_edge_and_the_slide_then_keeps_the_room() {
        let flipping = Placement {
            safe: SAFE,
            flip: true,
        };
        // At 1000 px there is no room right of the point on a 1024 px output: the card goes to its left, 1 px clear.
        let card = place_card(flipping, &menu_at((1000.0, 300.0), SAFE_ROOM), (0.0, 0.0), OUTPUT);
        assert_eq!((card.x, card.y), (779.0, 301.0));
        // At 700 px there is no room below the point: the card goes above it, then up to the dock's room.
        let card = place_card(flipping, &menu_at((100.0, 700.0), SAFE_ROOM), (0.0, 0.0), OUTPUT);
        assert_eq!((card.x, card.y), (101.0, 381.0));
    }

    #[test]
    fn a_backend_that_does_not_flip_only_slides() {
        let sliding = Placement {
            safe: SAFE,
            flip: false,
        };
        let card = place_card(sliding, &menu_at((1000.0, 300.0), SAFE_ROOM), (0.0, 0.0), OUTPUT);
        assert_eq!((card.x, card.y), (796.0, 301.0));
    }
}
