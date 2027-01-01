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
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::time::{Duration, Instant};

use bingux_ui::embed::{
    Appearance, EmbedRoot, KeyEvent, Modifiers as UiModifiers, OpenRequest, Parent, PointerButton,
    PopupBackend, PopupEvent, PopupRequest, Rect as UiRect, ScrollPhase, ScrollUnit, Token,
    resolve_popup,
};

use crate::Blur;
use crate::content::{
    Attach, Button, Content, Cursor, Damage, Frame, Input, Modifiers, TouchPhase,
};
use crate::follow;
use crate::look::{Border, Caps, Look, Shadow};
use crate::place::Rect;
use crate::shell::{Handle, Hooks, PopupId, PopupMotion, PopupSpec, Waker};
use crate::stage::{Nid, OutputInfo, Rgba};
use crate::worker::Worker;

/// How long a popup root is kept after its menu closed, for the next time the menu opens.
const KEEP: Duration = Duration::from_secs(60);

/// How many popup roots are kept at most (one per menu that was opened lately).
const KEEP_AT_MOST: usize = 4;
/// The root hears the primary button, and the others only when its content was told to forward them.
fn ui_button(button: Button, secondary: bool) -> Option<PointerButton> {
    match button {
        Button::Left => Some(PointerButton::Left),
        Button::Right if secondary => Some(PointerButton::Right),
        Button::Middle if secondary => Some(PointerButton::Middle),
        _ => None,
    }
}

fn ui_modifiers(modifiers: Modifiers) -> UiModifiers {
    UiModifiers {
        shift: modifiers.shift,
        ctrl: modifiers.ctrl,
        alt: modifiers.alt,
        logo: modifiers.logo,
    }
}

/// What the compositor's node shadow needs to look like the QML's `RectangularShadow` (`PopupShadow.qml`) for the same layer.
///
/// The two draw different curves. Qt's shader (`rectangularshadow.frag`, `QQuickRectangularShadowPrivate::updateSizeProperties`)
/// casts the shadow from the item's rectangle grown by `spread - 0.8 x blur` (it shrinks as the blur grows, so the blur reaches
/// inwards too), and falls off over `2.1 x blur + 1` px as `(1 - smoothstep)^2`, clipped at `blur + spread` px from the item. The
/// node shadow casts from the rectangle grown by `spread`, falls off over `blur` px as `1 - smoothstep` and is opaque at its edge.
/// A layer taken as listed therefore draws too dark and too far out, and a single scale of one number does not fit it.
///
/// The three constants map a token layer to the node's parameters so that, for the three layers of `POPUP_SHADOW`, the node's
/// profile follows Qt's analytic one to within 0.03 in transmitted light at every distance from the card on its bottom, top and
/// sides (`the_node_shadow_follows_qts_profile_at_every_distance`, which holds the model). They were fitted to that model, not to a
/// capture, so they hold for every card whatever its size. The pair they replace (opacity x 0.55, blur x 0.6) was fitted to
/// the luminance profile under one card with its wallpaper gradient in it, and is up to 0.16 of the light off Qt's profile
/// elsewhere.
///
/// How much of a token layer's opacity the node shadow takes.
pub const SHADOW_OPACITY: f32 = 0.83;
/// How much of a token layer's blur radius the node shadow takes: see [`SHADOW_OPACITY`].
pub const SHADOW_BLUR: f64 = 1.36;
/// How much of a token layer's blur radius the node shadow's spread is lowered by: see [`SHADOW_OPACITY`]. It stays under
/// 0.8 (Qt's own shrink) so that the shadow's shape, the card shrunk by this on every side, stays a rectangle for the shortest
/// card that takes the token (the empty search card, 64 px): a spread of -30 leaves 4 px.
pub const SHADOW_SHRINK: f64 = 0.59;

/// The node shadow that draws a shadow token's layer as the QML does: the one place the host turns a token (`POPUP_SHADOW`, the
/// layers of `PopupShadow.qml`) into the compositor's parameters, so every surface that takes its shadow from the token gets the
/// conversion ([`SHADOW_OPACITY`], [`SHADOW_BLUR`], [`SHADOW_SHRINK`]) and none repeats it. Offsets are the same in both renderers.
pub fn token_shadow(layer: &bingux_ui::style::desktop::ShadowLayer) -> Shadow {
    Shadow {
        offset_x: f64::from(layer.x),
        offset_y: f64::from(layer.y),
        blur: f64::from(layer.blur) * SHADOW_BLUR,
        spread: f64::from(layer.spread) - f64::from(layer.blur) * SHADOW_SHRINK,
        colour: Rgba::new(
            0,
            0,
            0,
            (layer.opacity * SHADOW_OPACITY * 255.0).round() as u8,
        ),
        inset: false,
    }
}

/// How wide the node shadow's fall is per sigma of the Gaussian it stands for: [`gaussian_shadow`].
const GAUSSIAN_FALL_PER_SIGMA: f64 = 3.76;

/// The node shadow that draws a Gaussian shadow token (`NOTIFICATION_SHADOW`: the tree's `blur` is twice the sigma, and the
/// edge of the shape grown by `spread` is where the shadow is half dark) as the tree draws it. The node shadow is opaque at the
/// edge of the shape it casts and falls off over `blur` px as `1 - smoothstep`; a Gaussian edge of sigma `s` has the same
/// slope at its middle when the fall is `1.5 / 0.3989 x s = 3.76 s` px wide, and the middle of the node's fall is half of it
/// past its edge, which the spread makes up for. [`token_shadow`] is the other conversion, for the layers that are Qt's
/// `RectangularShadow` curve: a token says which it is for by the function it goes through.
pub fn gaussian_shadow(layer: &bingux_ui::style::desktop::ShadowLayer) -> Shadow {
    let fall = f64::from(layer.blur) / 2.0 * GAUSSIAN_FALL_PER_SIGMA;
    Shadow {
        offset_x: f64::from(layer.x),
        offset_y: f64::from(layer.y),
        blur: fall,
        spread: f64::from(layer.spread) - fall / 2.0,
        colour: Rgba::new(0, 0, 0, (layer.opacity * 255.0).round() as u8),
        inset: false,
    }
}

/// The look a card of `chrome` has as node effects: its corner radius, the inner outline over the backdrop, the black stroke
/// outside it, the shadow layers ([`token_shadow`]) and the blur, each only when the chrome has it (a flat chrome has no shadow and
/// no blur). The buffer stays tight to the card and the tree paints only the fill, as [`ChromeDraw::Host`] says.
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
        shadows: chrome.shadows.iter().map(token_shadow).collect(),
        borders,
        blur: chrome.blur.then(Blur::default),
    }
}

/// The tokens a popup card of the shell's menus is drawn with in `appearance` on a renderer with `caps`: its scheme and accent, with
/// motion off when the appearance, the compositor or a flat renderer says so, and opaque when the renderer cannot blur or the
/// process asks for opaque surfaces.
pub fn menu_tokens(appearance: &Appearance, caps: &Caps) -> bingux_ui::theme::Tokens {
    let flat = !caps.program;
    let access = bingux_ui::access::Access::current();
    bingux_ui::theme::Tokens::with_access(
        bingux_ui::theme::accent_named(&appearance.accent).unwrap_or("blue"),
        appearance.scheme,
        bingux_ui::access::Access {
            reduced_motion: appearance.reduced_motion || caps.reduced_motion || flat,
            reduce_transparency: flat || access.reduce_transparency,
            ..access
        },
    )
}

/// The look of the shell's menus and panel cards (`ShellPopup.qml`, `PanelOutline.qml`): [`chrome_look`] of the popup chrome in
/// [`menu_tokens`], with no shadow (the QML's menus set no `windowShadow`). It is the form [`EmbedPopups::new`] takes.
pub fn menu_look(appearance: &Appearance, caps: &Caps) -> Look {
    let mut look = chrome_look(&bingux_ui::desktop::PopupChrome::of(&menu_tokens(
        appearance, caps,
    )));
    look.shadows.clear();
    look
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

/// A node's look as a function of the desktop's appearance and what the renderer draws: the form every card's look takes, so that
/// it can be worked out again when the scheme or the accent changes ([`EmbedContent::follow_look`]).
pub type LookOf = Rc<dyn Fn(&Appearance, &Caps) -> Look>;

/// The look a content keeps its node in, and where the node is.
struct Looking {
    of: LookOf,
    /// The host and the node, once the content is attached.
    target: Option<(Handle, Nid)>,
    /// What was last written to the node (or put in the popup's spec), so that an unchanged look is not written again.
    applied: Option<Look>,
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
    /// Whether the right and middle buttons reach the root (a bar's tray item answers them).
    secondary: bool,
    /// The backend whose pool this content keeps tidy (a surface's content: it is ticked when a kept root has idled too long).
    popups: Option<EmbedPopups>,
    /// How the root looks now, when it has an appearance of its own: a popup's root reads its opener's.
    appearance: Option<Appearance>,
    /// How many appearances of the follower ([`crate::follow`]) the root has taken.
    seen: u64,
    /// The look of the node the content draws in, kept in step with the appearance ([`Self::follow_look`]).
    looking: Option<Looking>,
}

impl EmbedContent {
    /// A root of `app` at `size` logical pixels and `scale`. Reads the interface font the first time in a process. It returns
    /// at once: every native plugin shares one thread, so nothing here may sleep. What a first frame waits for (icons rasterised
    /// on a worker, a font load) arrives later and wakes the shell through the content's waker, which paints the next frame.
    pub fn new<E: bingux_ui::embed::view::IntoElement>(
        app: impl Fn() -> E + 'static,
        size: (f32, f32),
        scale: f64,
        appearance: Appearance,
    ) -> Self {
        let seen = follow::generation();
        let appearance = follow::overlay(appearance);
        let root = EmbedRoot::new(app, size, scale, appearance.clone());
        let mut content = Self::from_root(root);
        content.appearance = Some(appearance);
        content.seen = seen;
        content
    }

    /// A root that was made elsewhere (a popup's).
    pub fn from_root(root: EmbedRoot) -> Self {
        Self {
            root: Held(Some(root)),
            scratch: Vec::new(),
            pool: Weak::new(),
            painted: Vec::new(),
            restore: None,
            secondary: false,
            popups: None,
            appearance: None,
            seen: follow::generation(),
            looking: None,
        }
    }

    /// The appearance the root draws with now: its own, or the follower's for a popup's root, which reads its opener's.
    fn appearance_now(&self) -> Appearance {
        self.appearance.clone().unwrap_or_else(follow::current)
    }

    /// The appearance this content's root was made with and follows, with the changes since: `None` for a popup's root, which has
    /// none of its own.
    pub fn appearance(&self) -> Option<&Appearance> {
        self.appearance.as_ref()
    }

    /// Turns reduced motion on or off for the root, and keeps the scheme and the accent the root follows. A flat renderer
    /// plays no motion, and says so here: replacing the appearance with a start-up one would drop what the follower gave it.
    pub fn set_reduced_motion(&mut self, reduced: bool) {
        let Some(current) = self.appearance.as_mut() else {
            return;
        };
        if current.reduced_motion == reduced {
            return;
        }
        current.reduced_motion = reduced;
        let current = current.clone();
        self.root.set_appearance(current);
        self.relook();
    }

    /// Makes the look of the node this content draws in a function of the appearance: the host writes it when the content is
    /// attached ([`Content::attached`], which the host calls for every surface and popup) and writes it again,
    /// in the turn that gives the root the new scheme or accent, whenever the look it gives has changed. The content hands the
    /// node's look to nobody else: a plugin never keeps an appearance of its own to draw a look from.
    pub fn follow_look(&mut self, look: impl Fn(&Appearance, &Caps) -> Look + 'static) {
        self.follow_look_of(Rc::new(look));
    }

    /// What Tab or Shift+Tab did at the end of the tree since the last call: `Some(true)` past the last focusable node,
    /// `Some(false)` past the first (see `EmbedRoot::take_focus_left`). Look after a frame is drawn: the wrap happens in a turn.
    pub fn take_focus_left(&mut self) -> Option<bool> {
        self.root.take_focus_left()
    }

    fn follow_look_of(&mut self, of: LookOf) {
        self.looking = Some(Looking {
            of,
            target: None,
            applied: None,
        });
    }

    /// Says the node the look is kept on is gone (a popup closed): nothing is written until the content is attached again.
    pub fn detach(&mut self) {
        if let Some(looking) = self.looking.as_mut() {
            looking.target = None;
            looking.applied = None;
        }
    }

    /// The look of the node now, for the [`PopupSpec`] of a popup this content is the content of (the look the host writes when it
    /// makes the node; it is not written again once the content is attached). [`Look::default`] when no look is followed.
    pub fn look(&mut self, caps: &Caps) -> Look {
        let appearance = self.appearance_now();
        let Some(looking) = self.looking.as_mut() else {
            return Look::default();
        };
        let look = (looking.of)(&appearance, caps);
        looking.applied = Some(look.clone());
        look
    }

    /// Writes the node's look again if the appearance changed it.
    fn relook(&mut self) {
        let appearance = self.appearance_now();
        let Some(looking) = self.looking.as_mut() else {
            return;
        };
        let Some((handle, node)) = looking.target.as_ref() else {
            return;
        };
        let look = (looking.of)(&appearance, &handle.caps());
        if looking.applied.as_ref() != Some(&look) {
            handle.set_look(*node, look.clone());
            looking.applied = Some(look);
        }
    }

    /// Gives the root the scheme and accent the follower has read since this content last looked ([`crate::follow`]). The
    /// popups a kept root would show again are dropped with their stale frames.
    fn take_appearance(&mut self) {
        let Some((generation, live)) = follow::since(self.seen) else {
            return;
        };
        self.seen = generation;
        match &mut self.appearance {
            Some(current) => {
                if current.scheme != live.scheme || current.accent != live.accent {
                    follow::take_followed(current, &live);
                    self.root.set_appearance(current.clone());
                }
            }
            // A popup's root reads its opener's tokens: it only has to draw again, once the opener has changed.
            None => self.root.set_appearance(live),
        }
        self.relook();
        self.restore = None;
        self.painted.clear();
        if let Some(inner) = self.pool.upgrade() {
            inner.pool.borrow_mut().clear();
        }
        if let Some(popups) = &self.popups {
            popups.inner.pool.borrow_mut().clear();
        }
    }

    /// Lets the root hear the right and middle buttons too. Components that answer only the primary button ignore them; a
    /// root that has none that act on them is better left without, as a menu is.
    pub fn forward_secondary_buttons(&mut self, forward: bool) {
        self.secondary = forward;
    }

    /// The root's id, which the popups it opens name it by ([`Parent::Window`]).
    pub fn id(&self) -> u64 {
        self.root.id()
    }

    /// The root, to read what its layout came out to be ([`EmbedRoot::components`]).
    pub fn root(&self) -> &EmbedRoot {
        &self.root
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
        // The host calls this for every buffer it makes for the content, and owes the compositor the whole of it. A root that
        // is shown again in a new buffer of the size and scale it had reports no change from either call above, and its next
        // frame would be empty: the new buffer would stay blank. A kept popup root with a frame saved for it puts that frame
        // in the buffer instead (`render`).
        if self.restore.is_none() {
            self.root.invalidate();
        }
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
                let Some(button) = ui_button(*button, self.secondary) else {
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
                    -crate::content::notches(*dx),
                    -crate::content::notches(*dy),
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
        self.take_appearance();
        // A frame a refresh after the last, a little less so that one that began late in its refresh still gets the next.
        self.root
            .set_frame_interval(crate::pace::thread_refresh().map(|refresh| refresh * 3 / 4));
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

    fn attached(&mut self, attach: &Attach) {
        if let Some(looking) = self.looking.as_mut() {
            looking.target = Some((attach.handle.clone(), attach.node));
        }
        self.relook();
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
    /// What the card was placed against: its parent's origin and the output it is kept on, to place it again when its size
    /// changes.
    place: Option<((f32, f32), UiRect)>,
    /// Tells its opener what happens to it.
    notify: Rc<dyn Fn(PopupEvent)>,
}

/// Decorates the content of a popup before the host takes it.
type Wrap = Box<dyn Fn(Box<dyn Content>) -> Box<dyn Content>>;

/// A popup of a backend as `dismiss_all` takes it: its token, its id and the opener's callback.
type Opened = (Token, PopupId, Rc<dyn Fn(PopupEvent)>);

/// The root of a popup that closed, with when it did.
struct Kept {
    root: EmbedRoot,
    /// What it painted last.
    pixels: Vec<u8>,
    since: Instant,
}

/// How old the last look at the memory pressure may be before the plugin asks for another: the figure it reads is a ten second
/// average, so a look a few seconds old says as much as one made now.
const PRESSURE_LOOK_EVERY: Duration = Duration::from_secs(2);

/// The kernel's pressure stall information for memory says tasks wait for it (the average of ten seconds is 5 or more). A kept root
/// is a luxury then. Reading the file is a wait on a lock of the kernel that the plugin thread must not make: on a machine with
/// work in every CPU a read of a file of `/proc` was asleep for tens of milliseconds, and for hundreds when the disk was busy
/// too, and a callback that sleeps holds every plugin. This is read by [`MemoryWatch`]'s thread only.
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

/// Whether the machine was short of memory when a thread of the plugin last looked. The plugin thread never looks itself: it asks
/// ([`MemoryWatch::short`]) and reads the answer of the last look, which is `false` until the first look has ended. A look is made
/// at most once in [`PRESSURE_LOOK_EVERY`], and only when something asks, so an idle plugin looks at nothing.
struct MemoryWatch {
    short: Arc<AtomicBool>,
    /// When the thread was last asked to look.
    asked: Cell<Option<Instant>>,
    /// Asks the thread for a look. Dropping it ends the thread, so it comes before the worker, which is dropped after it.
    asks: Option<Sender<()>>,
    _worker: Option<Worker>,
}

impl MemoryWatch {
    fn new() -> Self {
        Self::reading(memory_pressure)
    }

    /// A watch whose looks are `read`. When the thread cannot be started the machine is taken to have memory enough.
    fn reading(read: impl Fn() -> bool + Send + 'static) -> Self {
        let (asks, asked) = channel::<()>();
        let short = Arc::new(AtomicBool::new(false));
        let answer = Arc::clone(&short);
        let worker = Worker::spawn(
            "bingux-pressure",
            || {},
            move |stop| {
                while asked.recv().is_ok() && !stop.is_set() {
                    // Asks that came in during a look are answered by the next one.
                    while asked.try_recv().is_ok() {}
                    answer.store(read(), Ordering::Release);
                }
            },
        )
        .ok();
        Self {
            short,
            asked: Cell::new(None),
            asks: worker.is_some().then_some(asks),
            _worker: worker,
        }
    }

    /// The answer of the last look, after asking for a newer one when that is [`PRESSURE_LOOK_EVERY`] old. Does not wait.
    fn short(&self, now: Instant) -> bool {
        let due = self
            .asked
            .get()
            .is_none_or(|at| now.saturating_duration_since(at) >= PRESSURE_LOOK_EVERY);
        if due {
            self.asked.set(Some(now));
            if let Some(asks) = &self.asks {
                let _ = asks.send(());
            }
        }
        self.short.load(Ordering::Acquire)
    }
}

struct Inner {
    handle: Handle,
    look: LookOf,
    motion: Option<PopupMotion>,
    /// The scale each popup grows from along `motion` (`PopupSpec::zoom_from`), about the edge it hangs from.
    zoom_from: Cell<Option<f64>>,
    roots: RefCell<HashMap<u64, RootInfo>>,
    popups: RefCell<HashMap<Token, PopupInfo>>,
    next: Cell<Token>,
    /// Decorates the content of each popup the backend makes (a probe, for example).
    wrap: RefCell<Option<Wrap>>,
    /// The roots of popups that closed, in the order they closed: a menu that opens again takes its own back.
    pool: RefCell<Vec<Kept>>,
    /// What the kernel says of the machine's memory, looked at off the plugin thread ([`MemoryWatch`]).
    memory: MemoryWatch,
    /// Asks the host for a turn when a popup has gone, for an opener that counts its popups ([`EmbedPopups::open_count_of`]).
    waker: RefCell<Option<Waker>>,
}

/// bingux-ui's [`PopupBackend`] over the host's popups. Install one `Rc<EmbedPopups>` on every root of a surface
/// ([`EmbedRoot::set_popup_backend`]) and [`bind`](Self::bind) each root to its node.
#[derive(Clone)]
pub struct EmbedPopups {
    inner: Rc<Inner>,
}

impl EmbedPopups {
    /// A backend whose popups have `look` (their corners, shadow, border and blur are node effects: the buffers are tight)
    /// and move as `motion` says. The look is a function of the appearance: a popup that is open when the scheme or the accent
    /// changes has its look worked out again.
    pub fn new(
        handle: Handle,
        look: impl Fn(&Appearance, &Caps) -> Look + 'static,
        motion: Option<PopupMotion>,
    ) -> Self {
        Self {
            inner: Rc::new(Inner {
                handle,
                look: Rc::new(look),
                motion,
                zoom_from: Cell::new(None),
                roots: RefCell::default(),
                popups: RefCell::default(),
                next: Cell::new(1),
                wrap: RefCell::new(None),
                pool: RefCell::default(),
                memory: MemoryWatch::new(),
                waker: RefCell::new(None),
            }),
        }
    }

    /// Makes each popup of this backend open at `scale` and grow to its size along the motion's time and curve, about the middle
    /// of the edge it hangs from. It needs a motion: a backend with none plays no zoom.
    pub fn set_zoom_from(&self, scale: f64) {
        self.inner.zoom_from.set(Some(scale));
    }

    /// Makes the host take a turn whenever a popup of this backend has gone, however it ended (an outside click, its node
    /// leaving the tree, the opener closing it), so a content that counts [`open_count_of`](Self::open_count_of) hears of it.
    pub fn set_waker(&self, waker: Waker) {
        *self.inner.waker.borrow_mut() = Some(waker);
    }

    /// Makes `wrap` decorate the content of each popup this backend makes.
    pub fn set_wrap(&self, wrap: impl Fn(Box<dyn Content>) -> Box<dyn Content> + 'static) {
        *self.inner.wrap.borrow_mut() = Some(Box::new(wrap));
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

    /// Forgets a root that is gone, and the popup roots kept for its menus.
    pub fn unbind(&self, root_id: u64) {
        self.inner.roots.borrow_mut().remove(&root_id);
        self.inner
            .pool
            .borrow_mut()
            .retain(|kept| kept.root.opener() != Some(root_id));
    }

    /// The popups asked for and not closed, for the tests.
    pub fn open_count(&self) -> usize {
        self.inner.popups.borrow().len()
    }

    /// The popups the root `root_id` asked for and that are not closed: a root must outlive them, because they read its state.
    pub fn open_count_of(&self, root_id: u64) -> usize {
        self.inner
            .popups
            .borrow()
            .values()
            .filter(|info| info.root == root_id)
            .count()
    }

    /// Puts away every popup of this backend as an outside click does: each opener is told it was dismissed, then the card goes
    /// (it fades as it does for any close). For a panel that opens elsewhere in the shell.
    pub fn dismiss_all(&self) {
        let mine: Vec<Opened> = self
            .inner
            .popups
            .borrow()
            .iter()
            .map(|(token, info)| (*token, info.id, Rc::clone(&info.notify)))
            .collect();
        for (token, id, notify) in mine {
            notify(PopupEvent::Dismissed);
            self.inner.popups.borrow_mut().remove(&token);
            self.inner.handle.close_popup(id);
        }
    }
}

impl Inner {
    /// Keeps the root of a popup that closed, unless the machine is short of memory.
    fn keep(&self, root: EmbedRoot, pixels: Vec<u8>, now: Instant) {
        if self.memory.short(now) {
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
        if self.memory.short(now) {
            pool.clear();
            return;
        }
        pool.retain(|kept| now.duration_since(kept.since) < KEEP && !kept.root.orphaned());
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
        // The root that asked has gone since: its state is what the card reads, and nobody is left to hear of the popup.
        if request
            .window()
            .is_some_and(|window| !EmbedRoot::exists(window))
        {
            return None;
        }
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
            // The output as it is now: a mode change after the root was made moves the edges a popup is kept inside.
            let live = self.handle.output(&info.output.connector);
            (info.node, live.unwrap_or_else(|| info.output.clone()))
        };
        let bounds = UiRect {
            x: output.x as f32,
            y: output.y as f32,
            width: output.width as f32,
            height: output.height as f32,
        };
        let card = resolve_popup(
            request.placement(),
            (origin.0 as f32, origin.1 as f32),
            bounds,
        );
        let rect = Rect::new(
            f64::from(card.x),
            f64::from(card.y),
            f64::from(card.width),
            f64::from(card.height),
        );
        if let Some(info) = self.popups.borrow_mut().get_mut(&token) {
            info.rect = rect;
            info.place = Some(((origin.0 as f32, origin.1 as f32), bounds));
        }
        let (root, restore) = match self.take_kept(&request, token) {
            Some((root, pixels)) => (root, Some(pixels)),
            None => (EmbedRoot::popup(&request, token, output.scale), None),
        };
        let mut spec = PopupSpec::new("bingux-popup", Rect::default(), (rect.width, rect.height));
        spec.rect = Some(rect);
        spec.motion = self.motion;
        spec.zoom_from = self.zoom_from.get();
        // A card the toolkit says how to reveal (a menu: `ShellPopup`'s scale from 0.9 about the point it names) grows as it says;
        // any other (a dropdown's list) keeps the backend's own zoom, if it set one, or fades in place.
        if let (Some(motion), Some(reveal)) = (&mut spec.motion, request.placement().reveal) {
            motion.seconds = reveal.open_ms as f64 / 1000.0;
            if reveal.open_ms > 0 && reveal.from_scale != 1.0 {
                spec.zoom_from = Some(f64::from(reveal.from_scale));
                spec.zoom_origin = Some((
                    f64::from(reveal.origin.0).clamp(0.0, 1.0),
                    f64::from(reveal.origin.1).clamp(0.0, 1.0),
                ));
            }
        }
        // The opener handles Escape and everything else: it keeps the keyboard and closes the menu through the backend.
        spec.close_on_escape = false;
        spec.keyboard = request.takes_keyboard();
        spec.parent = parent_popup;
        spec.key_target = Some(node);
        spec.hooks = Hooks {
            on_open: Some(Rc::new({
                let notify = Rc::clone(&notify);
                move || notify(PopupEvent::Ready)
            })),
            on_dismiss: Some(Rc::new(move || notify(PopupEvent::Dismissed))),
            // A popup the user dismissed is closed by the host: its opener answers `Dismissed` by forgetting the token, so it
            // never calls `close` for it. The record goes when the popup does, however it ended.
            on_close: Some(Rc::new({
                let inner = Rc::downgrade(self);
                move || {
                    if let Some(inner) = inner.upgrade() {
                        inner.popups.borrow_mut().remove(&token);
                        if let Some(waker) = inner.waker.borrow().as_ref() {
                            waker.wake();
                        }
                    }
                }
            })),
            ..Hooks::default()
        };
        let mut popup = EmbedContent::from_root(root);
        popup.follow_look_of(Rc::clone(&self.look));
        spec.look = popup.look(&self.handle.caps());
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
        let notify = request.notifier();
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
                place: None,
                notify,
            },
        );
        token
    }

    fn resize(&self, token: Token, placement: &PopupRequest) {
        let (id, moved, rect) = {
            let mut popups = self.inner.popups.borrow_mut();
            let Some(info) = popups.get_mut(&token) else {
                return;
            };
            // A card placed against an anchor keeps the edge it hangs from when its size changes (an app menu over its tile
            // grows upward): it is placed again, and moves when that puts it somewhere else.
            let placed = info.place.map(|(origin, bounds)| {
                let card = resolve_popup(placement, origin, bounds);
                Rect::new(
                    f64::from(card.x),
                    f64::from(card.y),
                    f64::from(card.width),
                    f64::from(card.height),
                )
            });
            let rect = placed.unwrap_or(Rect::new(
                info.rect.x,
                info.rect.y,
                f64::from(placement.size.0),
                f64::from(placement.size.1),
            ));
            let moved = (rect.x != info.rect.x, rect.y != info.rect.y);
            info.rect = rect;
            (info.id, moved, rect)
        };
        let handle = &self.inner.handle;
        if moved.0 {
            handle.set_popup_number(id, "x", rect.x);
        }
        if moved.1 {
            handle.set_popup_number(id, "y", rect.y);
        }
        handle.resize_popup(id, (rect.width, rect.height));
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
    use std::cell::RefCell;

    use bingux_ui::desktop::PopupChrome;
    use bingux_ui::embed::view::{
        ContainerSizeExt, Event, EventHandlersExt, IntoElement, PointerEventData, Size, rect,
    };
    use bingux_ui::embed::{Adjust, Edge, Insets, PopupRequest};
    use bingux_ui::style::desktop::POPUP_SHADOW;

    use super::*;

    /// The buttons a root heard, by the name freya gives them.
    fn heard(secondary: bool, pressed: &[Button]) -> Vec<String> {
        let log = Rc::new(RefCell::new(Vec::new()));
        let sink = Rc::clone(&log);
        let mut content = EmbedContent::new(
            move || {
                let sink = Rc::clone(&sink);
                rect()
                    .width(Size::fill())
                    .height(Size::fill())
                    .on_pointer_down(move |event: Event<PointerEventData>| {
                        sink.borrow_mut()
                            .push(format!("{:?}", event.data().button()));
                    })
                    .into_element()
            },
            (100.0, 100.0),
            1.0,
            Appearance::default(),
        );
        content.forward_secondary_buttons(secondary);
        let caps = Caps::default();
        content.resize(100.0, 100.0, 1.0, &caps);
        let mut frame = Frame::new(100, 100);
        content.render(&mut frame);
        for button in pressed {
            content.input(&Input::PointerMove { x: 50.0, y: 50.0 });
            content.input(&Input::PointerButton {
                x: 50.0,
                y: 50.0,
                button: *button,
                pressed: true,
            });
            content.tick(Instant::now());
        }
        log.borrow().clone()
    }

    #[test]
    fn a_root_that_asks_for_them_hears_the_right_and_middle_buttons() {
        let heard = heard(true, &[Button::Left, Button::Right, Button::Middle]);
        assert_eq!(heard, ["Some(Left)", "Some(Right)", "Some(Middle)"]);
    }

    #[test]
    fn a_root_that_does_not_ask_hears_the_primary_button_only() {
        let heard = heard(false, &[Button::Left, Button::Right, Button::Middle]);
        assert_eq!(heard, ["Some(Left)"]);
    }

    fn dark_tokens(flat: bool) -> bingux_ui::theme::Tokens {
        let tokens =
            bingux_ui::theme::Tokens::new("blue", bingux_ui::theme::Scheme::PreferDark, false);
        if flat {
            tokens.flat_desktop()
        } else {
            tokens.desktop()
        }
    }

    #[test]
    fn a_shadow_token_layer_is_drawn_at_the_strength_qt_draws_it() {
        // `POPUP_SHADOW`'s first layer: 0, 18, blur 64, spread 8, opacity 0.38.
        let shadow = token_shadow(&POPUP_SHADOW[0]);
        assert_eq!((shadow.offset_x, shadow.offset_y), (0.0, 18.0));
        assert!(
            (shadow.blur - 64.0 * SHADOW_BLUR).abs() < 1e-9,
            "the blur is scaled: {shadow:?}"
        );
        assert!(
            (shadow.spread - (8.0 - 64.0 * SHADOW_SHRINK)).abs() < 1e-9,
            "the spread is lowered by the shrink Qt's shader applies: {shadow:?}"
        );
        assert_eq!(shadow.colour, Rgba::new(0, 0, 0, 80), "0.38 x 0.83 of 255");
        assert!(!shadow.inset);
    }

    /// `smoothstep(0, edge, x)`.
    fn smoothstep(edge: f64, x: f64) -> f64 {
        let t = (x / edge).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    }

    /// The share of light that gets through the token's shadow `d` px beyond the card's edge, on the card's bottom (`side` 1),
    /// top (-1) or side (0), as Qt's `RectangularShadow` draws it: each layer casts from the rectangle grown by
    /// `spread - 0.8 x blur`, moved by the layer's offset, falls off over `2.1 x blur + 1` px as `(1 - smoothstep)^2` and ends
    /// `blur + spread` px from the item (`rectangularshadow.frag`, `QQuickRectangularShadowPrivate::updateSizeProperties`).
    fn qt_transmitted(d: f64, side: f64) -> f64 {
        POPUP_SHADOW.iter().fold(1.0, |light, layer| {
            let (blur, spread) = (f64::from(layer.blur), f64::from(layer.spread));
            let shift = side * f64::from(layer.y);
            if d > blur + spread + shift {
                return light;
            }
            let covered = 1.0 - smoothstep(2.1 * blur + 1.0, d - shift - (spread - 0.8 * blur));
            light * (1.0 - f64::from(layer.opacity) * covered * covered)
        })
    }

    /// The same for the node shadows `shadows`: each casts from the rectangle grown by its spread, moved by its offset, and falls
    /// off over its blur as `1 - smoothstep`.
    fn node_transmitted(shadows: &[Shadow], d: f64, side: f64) -> f64 {
        shadows.iter().fold(1.0, |light, shadow| {
            let covered = 1.0 - smoothstep(shadow.blur, d - side * shadow.offset_y - shadow.spread);
            light * (1.0 - f64::from(shadow.colour.a) / 255.0 * covered)
        })
    }

    /// How much of the light the toast's shadow stops in each row under the card, in the QML reference capture of one toast over
    /// a gradient (the row under the card first), and in the two rows beside it.
    const REFERENCE_BELOW: [f64; 7] = [0.39, 0.354, 0.157, 0.083, 0.039, 0.022, 0.009];
    const REFERENCE_BESIDE: [f64; 2] = [0.035, 0.01];

    #[test]
    fn the_toast_shadow_draws_the_darkness_the_reference_shows_under_and_beside_the_card() {
        let node = gaussian_shadow(&bingux_ui::style::desktop::NOTIFICATION_SHADOW);
        let stopped = |d: f64, side: f64| 1.0 - node_transmitted(&[node], d, side);
        for (row, measured) in REFERENCE_BELOW.iter().enumerate() {
            let got = stopped(row as f64 + 0.5, 1.0);
            assert!(
                (got - measured).abs() < 0.045,
                "row {row} under the card stops {got} of the light, the reference {measured}"
            );
        }
        for (row, measured) in REFERENCE_BESIDE.iter().enumerate() {
            let got = stopped(row as f64 + 0.5, 0.0);
            assert!(
                (got - measured).abs() < 0.045,
                "row {row} beside the card stops {got} of the light, the reference {measured}"
            );
        }
        assert!(
            stopped(0.5, -1.0) < 0.01,
            "there is no shadow above the card"
        );
        assert_eq!(node.colour.a, 115, "0.45 of 255");
    }

    #[test]
    fn the_node_shadow_follows_qts_profile_at_every_distance() {
        let tokens = dark_tokens(false);
        for chrome in [PopupChrome::of(&tokens), PopupChrome::overlay(&tokens)] {
            let shadows = chrome_look(&chrome).shadows;
            for (name, side) in [("below", 1.0), ("above", -1.0), ("beside", 0.0)] {
                let worst = (0..=110)
                    .map(|d| {
                        let d = f64::from(d);
                        (node_transmitted(&shadows, d, side) - qt_transmitted(d, side)).abs()
                    })
                    .fold(0.0, f64::max);
                assert!(
                    worst < 0.03,
                    "the node shadow {name} the card is {worst} of the light off Qt's"
                );
            }
        }
    }

    #[test]
    fn the_node_shadow_keeps_its_shape_for_the_shortest_card_that_takes_the_token() {
        // The node clamps the shape it casts from to a pixel: a card shorter than twice the spread's shrink would cast from a
        // line, not a rectangle. The empty search card is 64 px high.
        for shadow in chrome_look(&PopupChrome::of(&dark_tokens(false))).shadows {
            assert!(
                64.0 + 2.0 * shadow.spread >= 1.0,
                "a 64 px card still has a shape under {shadow:?}"
            );
        }
    }

    #[test]
    fn every_card_that_takes_the_popup_shadow_from_the_token_gets_the_conversion() {
        let expected: Vec<Shadow> = POPUP_SHADOW.iter().map(token_shadow).collect();
        let tokens = dark_tokens(false);
        for chrome in [PopupChrome::of(&tokens), PopupChrome::overlay(&tokens)] {
            assert_eq!(chrome_look(&chrome).shadows, expected);
        }
    }

    #[test]
    fn a_flat_card_has_no_shadow_and_no_blur() {
        let look = chrome_look(&PopupChrome::of(&dark_tokens(true)));
        assert!(look.shadows.is_empty());
        assert!(look.blur.is_none());
    }

    const GPU: Caps = Caps {
        shadow: true,
        inset_shadow: true,
        border: true,
        background: true,
        program: true,
        reduced_motion: false,
    };

    #[test]
    fn a_menu_has_no_shadow_and_a_renderer_without_blur_gets_the_flat_palette() {
        let appearance = Appearance::default();
        let gpu = menu_look(&appearance, &GPU);
        assert!(
            gpu.shadows.is_empty(),
            "the QML's menus set no `windowShadow`"
        );
        assert!(gpu.blur.is_some());
        let software = menu_look(
            &appearance,
            &Caps {
                program: false,
                ..GPU
            },
        );
        assert!(software.shadows.is_empty() && software.blur.is_none());
        assert_ne!(gpu.borders, software.borders, "the flat outline is opaque");
    }

    #[test]
    fn a_look_is_worked_out_from_the_appearance_it_is_given() {
        // `Theme.qml` has one set of surfaces: the scheme changes the accent and no edge of a card.
        let dark = menu_look(&Appearance::default(), &GPU);
        let light = menu_look(
            &Appearance {
                scheme: bingux_ui::theme::Scheme::PreferLight,
                accent: "red".to_owned(),
                ..Appearance::default()
            },
            &GPU,
        );
        assert_eq!(dark, light);
    }

    #[test]
    fn turning_reduced_motion_on_keeps_the_scheme_and_accent_the_root_follows() {
        let mut content = EmbedContent::new(
            rect,
            (10.0, 10.0),
            1.0,
            Appearance {
                accent: "red".to_owned(),
                scheme: bingux_ui::theme::Scheme::PreferLight,
                ..Appearance::default()
            },
        );
        content.set_reduced_motion(true);
        let kept = content
            .appearance()
            .expect("a surface's root has an appearance");
        assert!(kept.reduced_motion);
        assert_eq!(kept.accent, "red");
        assert_eq!(kept.scheme, bingux_ui::theme::Scheme::PreferLight);
    }

    const OUTPUT: UiRect = UiRect {
        x: 0.0,
        y: 0.0,
        width: 1024.0,
        height: 768.0,
    };

    /// The room a shell with a bar on top and a dock below keeps: what `DeskMenuAt::request` asks for.
    const SAFE_ROOM: Insets = Insets {
        left: 8.0,
        top: 40.0,
        right: 8.0,
        bottom: 112.0,
    };

    /// A menu at a point, as `DeskMenuAt::Point` asks for it: 1 px clear of the point on whichever side has room.
    fn menu_at(point: (f32, f32), keep_clear: Insets, adjust: Adjust) -> PopupRequest {
        PopupRequest {
            anchor: UiRect {
                x: point.0 - 1.0,
                y: point.1 - 1.0,
                width: 2.0,
                height: 2.0,
            },
            edge: Edge::BottomRight,
            gravity: Edge::BottomRight,
            adjust,
            size: (220.0, 275.0),
            keep_clear,
            reveal: None,
        }
    }

    fn card(request: &PopupRequest) -> (f32, f32) {
        let card = resolve_popup(request, (0.0, 0.0), OUTPUT);
        (card.x, card.y)
    }

    #[test]
    fn the_room_a_request_keeps_clear_is_applied_once() {
        // Under the bar the card is slid to the bar's edge, not 40 px further; at the side, to 8 px, not 16.
        let request = menu_at((100.0, 14.0), SAFE_ROOM, Adjust::ALL);
        assert_eq!(card(&request), (101.0, 40.0));
        let request = menu_at((2.0, 60.0), SAFE_ROOM, Adjust::ALL);
        assert_eq!(card(&request), (8.0, 61.0));
    }

    #[test]
    fn a_request_that_keeps_nothing_clear_gets_no_room_from_the_host() {
        let request = menu_at((100.0, 14.0), Insets::NONE, Adjust::ALL);
        assert_eq!(card(&request), (101.0, 15.0));
    }

    #[test]
    fn a_flip_tests_the_outputs_edge_and_the_slide_then_keeps_the_room() {
        // At 1000 px there is no room right of the point on a 1024 px output: the card goes to its left, 1 px clear.
        let request = menu_at((1000.0, 300.0), SAFE_ROOM, Adjust::ALL);
        assert_eq!(card(&request), (779.0, 301.0));
        // At 700 px there is no room below the point: the card goes above it, then up to the dock's room.
        let request = menu_at((100.0, 700.0), SAFE_ROOM, Adjust::ALL);
        assert_eq!(card(&request), (101.0, 381.0));
        // At 450 px the card fits the output but runs into the dock's room: it slides up and does not flip.
        let request = menu_at((100.0, 450.0), SAFE_ROOM, Adjust::ALL);
        assert_eq!(card(&request), (101.0, 381.0));
    }

    #[test]
    fn a_request_that_does_not_flip_only_slides() {
        let slide = Adjust {
            flip_x: false,
            flip_y: false,
            slide_x: true,
            slide_y: true,
        };
        let request = menu_at((1000.0, 300.0), SAFE_ROOM, slide);
        assert_eq!(card(&request), (796.0, 301.0));
    }

    /// A root whose tree never goes quiet (a spinner turns for ever) is made without sleeping: every native plugin shares one
    /// thread, so a plugin that waited for its first frame to settle would hold up the turns of all the others. It used to wait
    /// 200 ms.
    #[test]
    fn making_a_root_that_never_goes_quiet_does_not_sleep_the_plugin_thread() {
        use bingux_ui::embed::view::{ChildrenExt, rect};
        use bingux_ui::prelude::{SpinnerSize, spinner};
        // The first root of a process reads the interface font: that is a cold cost, not the wait this test is about.
        drop(EmbedContent::new(
            rect,
            (10.0, 10.0),
            1.0,
            Appearance::default(),
        ));
        let started = std::time::Instant::now();
        let content = EmbedContent::new(
            || rect().child(spinner(SpinnerSize::Large)),
            (200.0, 100.0),
            1.0,
            Appearance::default(),
        );
        let took = started.elapsed();
        assert!(
            took < Duration::from_millis(100),
            "a root was made in {took:?}: it must not wait for a first frame to settle"
        );
        drop(content);
    }

    /// The plugin thread never reads the pressure file itself: a read of a file of `/proc` can sleep for as long as the kernel's lock
    /// for it is held, and a callback that sleeps holds every plugin. The look runs on the watch's own thread, and the question about
    /// the machine's memory does not wait for it.
    #[test]
    fn the_memory_pressure_is_looked_at_off_the_asking_thread_and_never_waited_for() {
        let (looked, seen) = std::sync::mpsc::channel();
        let watch = MemoryWatch::reading(move || {
            let _ = looked.send(std::thread::current().id());
            std::thread::sleep(Duration::from_millis(400));
            true
        });
        let began = Instant::now();
        let start = Instant::now();
        assert!(
            !watch.short(start),
            "no look has ended, so the machine is taken to have memory enough"
        );
        let took = began.elapsed();
        assert!(
            took < Duration::from_millis(100),
            "the question waited {took:?} for a look that takes 400 ms"
        );
        let on = seen
            .recv_timeout(Duration::from_secs(10))
            .expect("the look starts");
        assert_ne!(
            on,
            std::thread::current().id(),
            "the look ran on the asking thread"
        );
        // The look ends, and a later question hears its answer.
        let mut at = start;
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            at += PRESSURE_LOOK_EVERY;
            if watch.short(at) {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "the answer of the look never arrived"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Questions that come close together make one look, so a surface that ticks every frame asks for one every
    /// [`PRESSURE_LOOK_EVERY`] and no more.
    #[test]
    fn questions_close_together_make_one_look() {
        let looks = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = Arc::clone(&looks);
        let watch = MemoryWatch::reading(move || {
            counted.fetch_add(1, Ordering::SeqCst);
            false
        });
        let start = Instant::now();
        for frame in 0..100 {
            watch.short(start + Duration::from_millis(16 * frame));
        }
        let settled = |wanted: usize| {
            let deadline = Instant::now() + Duration::from_secs(10);
            while looks.load(Ordering::SeqCst) < wanted && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(10));
            }
            std::thread::sleep(Duration::from_millis(100));
            looks.load(Ordering::SeqCst)
        };
        assert_eq!(
            settled(1),
            1,
            "a hundred frames within two seconds looked more than once"
        );
        watch.short(start + PRESSURE_LOOK_EVERY);
        assert_eq!(
            settled(2),
            2,
            "a question two seconds later makes the next look"
        );
    }
}
