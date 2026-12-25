//! A bingux-ui root without a window.
//!
//! An [`EmbedRoot`] mounts what an application's window root mounts (the tokens, the overlay
//! host with menus, dialogs and tooltips, the root's keyboard navigation) and draws it into a
//! buffer the host owns. The host is a program that has a surface but no window system of its
//! own to hand Freya, such as a Gnoblin plugin drawing into a `buffer` node: it forwards its
//! input, asks when to draw, and sends what changed.
//!
//! ```ignore
//! let mut root = EmbedRoot::new(|| bar().into_element(), (1920.0, 32.0), 1.0, Appearance::default());
//! root.set_waker(|| wake_the_event_loop());
//! let mut pixels = vec![0u8; root.pixel_buffer_len()];
//! loop {
//!     // on input: root.pointer_move(x, y); root.key(&KeyEvent::down("Return", "\r")); ...
//!     root.tick(Instant::now());
//!     if root.next_frame_due().is_some_and(|due| due <= Instant::now()) {
//!         let damage = root.render(&mut pixels);
//!         if !damage.is_empty() { send(&pixels, damage.rects()); }
//!     }
//!     // sleep until root.next_frame_due() or the next wake-up
//! }
//! ```
//!
//! # What the host does
//!
//! - **Time.** [`tick`](EmbedRoot::tick) runs what is ready: tasks, animations, events, layout.
//!   Call it when the host was woken ([`set_waker`](EmbedRoot::set_waker) says when a task became
//!   ready on another thread, or another root wrote state this one reads), after input, and when
//!   [`next_frame_due`](EmbedRoot::next_frame_due) says so. [`render`](EmbedRoot::render) paints;
//!   it costs nothing while nothing changed, and it is what lets animations run on: an animation
//!   steps on the first tick after a frame, so `next_frame_due` gives a time for it. A host that
//!   turns only for a wake or that time never stops a motion half way. A
//!   [`settle`](EmbedRoot::settle) before the first frame lets icons that rasterise on a worker
//!   arrive, so the first frame is not blank.
//! - **Units.** Sizes and pointer positions are logical pixels; the buffer is
//!   `size * scale` pixels, rounded ([`pixel_size`](EmbedRoot::pixel_size)).
//! - **Popups.** A menu, submenu, dropdown or popover that would open an `xdg_popup` asks the
//!   [`PopupBackend`] installed with [`set_popup_backend`](EmbedRoot::set_popup_backend). The
//!   backend makes a surface placed against the request's anchor, and draws the card in it with
//!   [`EmbedRoot::popup`]: a second root in the same process that shares the opener's reactive
//!   state. The opener keeps the keyboard: send the keys a popup surface gets to the root the
//!   popup grew from. With no backend, popups are drawn inside the root, clipped to its buffer.
//! - **A popup cannot outlive its opener.** A popup root reads the state of the root it grew from (its tokens, its overlays, what
//!   the opener provided), and that state goes when the opener's runner does. The embed layer keeps the rule for every host, whatever
//!   order a host or a plugin drops things in. Every popup of a root is a panel's, and the panel closes it when its root is dropped
//!   (the panel's `use_drop`). A popup root whose opener is gone ([`orphaned`](EmbedRoot::orphaned)) takes no input, ticks nothing, draws nothing and
//!   wants no frame: its card may still be fading out in the host, frozen, until the host drops it. What the backend tells the opener
//!   of a popup ([`OpenRequest::notify`]) writes the opener's state, so it is dropped once the opener is gone, and a host builds no
//!   popup for a root that has gone since it asked ([`EmbedRoot::exists`]).
//! - **Windows.** What a tree asks of its window ([`WindowRequest`]: a title, a close, a drag)
//!   is collected for [`take_requests`](EmbedRoot::take_requests).
//!
//! Nothing here is thread safe: roots, popup backends and the host's calls live on one thread,
//! the one that runs [`tick`](EmbedRoot::tick). Without the `winit` feature a build links no
//! winit, glutin or ash.
//!
//! # Differences from an application window
//!
//! There is no drag and drop with other programs and no native popup windows from the root
//! itself; the clipboard is the process's own (text copied in one root pastes in another, and
//! not outside); `Application::run`, `shell::with_window` and tab tear-off windows do not exist.
//! The rest of bingux-ui behaves as in a window.

mod core;
mod damage;
mod keys;
#[cfg(all(test, feature = "testing"))]
mod paint_tests;
mod popup;
mod shared;
#[cfg(all(test, feature = "testing"))]
mod tests;

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use freya::prelude::*;

pub use crate::host::{TitlebarClick, WindowRequest};
pub use crate::platform::appearance::{
    Watch as AppearanceWatch, watch_session as watch_session_appearance,
};
pub use crate::popup_windows::backend::{OpenRequest, Parent, PopupBackend, PopupEvent, Token};
pub use crate::popup_windows::place::{
    Adjust, Edge, Insets, PopupRequest, resolve as resolve_popup,
};
pub use crate::shell::panel::PanelRect as Rect;
pub use crate::theme::Scheme;
pub(crate) use core::shared_collection;
pub use core::{
    abandon_warm_up, expect_warm_up, prepare_thread, take_notes, text_engine_ready,
    warm_process_caches, warm_process_caches_with,
};
pub use shared::Shared;

/// How long the frames since the last [`take_frame_stages`] spent in each stage, in milliseconds, one entry per
/// occurrence: layout of the tree, painting into the buffer, and comparing the buffer with the last frame's for damage.
/// `plan_ms` is the part of painting spent deciding what to paint (recording the tree and comparing it with the last
/// frame's record), which `paint_ms` includes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FrameStages {
    pub layout_ms: Vec<f64>,
    pub paint_ms: Vec<f64>,
    pub compare_ms: Vec<f64>,
    pub plan_ms: Vec<f64>,
}

/// How long the passes of a pump took since the last [`take_pump_stages`], in milliseconds, on this thread: running the components and
/// diffing the tree (`build`), applying what changed to the layout tree (`apply`), catching up with fonts that arrived (`fonts`),
/// laying out and measuring (`measure`), running the tasks and timers that were ready (`tasks`), handing the queued input to the
/// components (`events`) and updating the accessibility tree (`access`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PumpStages {
    pub build_ms: f64,
    pub apply_ms: f64,
    pub fonts_ms: f64,
    pub measure_ms: f64,
    pub tasks_ms: f64,
    pub events_ms: f64,
    pub access_ms: f64,
    /// Making a root: the process's globals, its fonts and text engine, and the first pump of its tree.
    pub root_globals_ms: f64,
    pub root_fonts_ms: f64,
    pub root_pump_ms: f64,
}

thread_local! {
    static PUMP: std::cell::Cell<[f64; 10]> = const { std::cell::Cell::new([0.0; 10]) };
}

/// Adds the time since `began` to pass `index` of the pump.
pub(crate) fn pump_stage(index: usize, began: Instant) {
    PUMP.with(|stages| {
        let mut now = stages.get();
        now[index] += began.elapsed().as_secs_f64() * 1000.0;
        stages.set(now);
    });
}

/// The pump pass times of this thread since the last call.
pub fn take_pump_stages() -> PumpStages {
    let [
        build_ms,
        apply_ms,
        fonts_ms,
        measure_ms,
        tasks_ms,
        events_ms,
        access_ms,
        root_globals_ms,
        root_fonts_ms,
        root_pump_ms,
    ] = PUMP.with(|stages| stages.replace([0.0; 10]));
    PumpStages {
        build_ms,
        apply_ms,
        fonts_ms,
        measure_ms,
        tasks_ms,
        events_ms,
        access_ms,
        root_globals_ms,
        root_fonts_ms,
        root_pump_ms,
    }
}

/// How long each component's own render took on this thread since the last call, in milliseconds, longest first, with the
/// components of one type added up: where a first pump goes (a name is the component's type). Recorded while
/// [`time_frame_stages`] is on.
pub fn take_component_times() -> Vec<(String, f64, usize)> {
    let mut sums: std::collections::BTreeMap<&'static str, (f64, usize)> =
        std::collections::BTreeMap::new();
    for (name, took) in freya_core::bingux_frame::take_components() {
        let entry = sums.entry(name).or_default();
        entry.0 += took.as_secs_f64() * 1000.0;
        entry.1 += 1;
    }
    let mut list: Vec<(String, f64, usize)> = sums
        .into_iter()
        .map(|(name, (ms, count))| (name.to_owned(), ms, count))
        .collect();
    list.sort_by(|a, b| b.1.total_cmp(&a.1));
    list
}

/// Starts timing the stages of every frame of the process (a few clock reads a frame); see [`take_frame_stages`].
pub fn time_frame_stages() {
    freya_core::bingux_frame::enable();
}

/// The stage times recorded since the last call.
pub fn take_frame_stages() -> FrameStages {
    let (layout_ms, paint_ms, compare_ms) = freya_core::bingux_frame::take();
    FrameStages {
        layout_ms,
        paint_ms,
        compare_ms,
        plan_ms: freya_core::bingux_frame::take_plan(),
    }
}

/// The CPU time this thread spent comparing frames painted in parts with whole paints (`BINGUX_UI_PAINT_CHECK`, and every
/// build with the `testing` feature) since the last call. A host that times its turns takes this out of them: the check
/// paints each frame a second time to find a node the damage missed, and is not what a frame costs.
pub fn take_paint_check_time() -> std::time::Duration {
    core::take_check_time()
}

/// Everything a plugin builds its elements from, so it names no Freya crate: the elements
/// (`rect`, `label`), the hooks (`use_state`, `use_side_effect`), `Component` and `Element`.
/// Bingux's own components are in [`prelude`](crate::prelude).
pub mod view {
    pub use freya::prelude::*;
}

use self::core::Core;
use crate::popup_windows::InstalledBackend;
use crate::shell::overlays::{OverlayHost, OverlayProbe};
use crate::theme::{SharedTokens, Tokens};

/// How a root looks: what a window reads from the desktop's settings, given by the host instead.
#[derive(Clone, Debug, PartialEq)]
pub struct Appearance {
    /// The accent colour's name: one of [`theme::accent_names`](crate::theme::accent_names)
    /// (`"blue"`, `"teal"`, ...). An unknown name is the first of them.
    pub accent: String,
    /// The colour scheme.
    pub scheme: Scheme,
    /// Motion that is not essential is skipped: every transition is instant.
    pub reduced_motion: bool,
    /// The radius in logical pixels of the corner the host rounds its surfaces to
    /// ([`Radius::Window`](crate::style::Radius::Window)). It is set for the whole process.
    pub corner_radius: f32,
}

impl Default for Appearance {
    /// What `bingux.toml` and the environment pin, and the shell's own defaults (dark, blue)
    /// for the rest; nothing is read from the system's settings, which blocks.
    fn default() -> Self {
        let startup = crate::platform::appearance::startup();
        Self {
            accent: startup.accent.to_string(),
            scheme: startup.scheme,
            reduced_motion: startup.reduced_motion,
            corner_radius: 12.0,
        }
    }
}

impl Appearance {
    /// What the desktop's settings say now: the colour scheme, accent and reduced motion, settled
    /// from every source the way a window's are (the environment's `BINGUX_*` pins first, then the
    /// portal, `bingux.toml`, GTK's files and gsettings; see [`crate::platform::appearance`]).
    /// The corner radius is [`Appearance::default`]'s. Blocks, so call it off the thread that
    /// draws; [`watch_appearance`] says when to call it again.
    pub fn session() -> Self {
        let current = crate::platform::appearance::current();
        Self {
            accent: current.accent.to_string(),
            scheme: current.scheme,
            reduced_motion: current.reduced_motion,
            ..Self::default()
        }
    }

    fn tokens(&self) -> Tokens {
        let accent = crate::theme::accent_named(&self.accent)
            .or_else(|| crate::theme::accent_names().next())
            .unwrap_or("blue");
        crate::access::set(crate::access::Access {
            reduced_motion: self.reduced_motion,
            ..crate::access::Access::current()
        });
        crate::style::set_window_radius(self.corner_radius);
        Tokens::new(accent, self.scheme, self.reduced_motion)
    }
}

/// The modifier keys held with a key or a pointer event.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    /// The Super (Windows, Command) key.
    pub logo: bool,
}

impl Modifiers {
    fn freya(self) -> freya::prelude::Modifiers {
        let mut held = freya::prelude::Modifiers::empty();
        held.set(freya::prelude::Modifiers::SHIFT, self.shift);
        held.set(freya::prelude::Modifiers::CONTROL, self.ctrl);
        held.set(freya::prelude::Modifiers::ALT, self.alt);
        held.set(freya::prelude::Modifiers::META, self.logo);
        held
    }
}

/// Whether a key went down or up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyState {
    Down,
    Up,
}

/// One key event, as the compositor's keymap gave it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyEvent<'a> {
    pub state: KeyState,
    /// The keysym's name (`"Return"`, `"BackSpace"`, `"Left"`, `"a"`, `"ISO_Left_Tab"`).
    pub keysym: &'a str,
    /// The text the key made with the modifiers held; empty for a key that makes none (an arrow,
    /// Escape). A chord with Ctrl makes a control character here: leave it, the keysym names the
    /// key.
    pub text: &'a str,
    /// The modifiers held when the key went down or up, as the keymap's state has them.
    pub modifiers: Modifiers,
    /// The physical key by its W3C name (`"KeyC"`, `"Digit1"`), for shortcuts that must work
    /// in any layout; `None` when the host does not know it.
    pub code: Option<&'a str>,
}

impl<'a> KeyEvent<'a> {
    /// A key press with no modifiers and no physical key.
    pub fn down(keysym: &'a str, text: &'a str) -> Self {
        Self {
            state: KeyState::Down,
            keysym,
            text,
            modifiers: Modifiers::default(),
            code: None,
        }
    }

    /// A key release with no modifiers and no physical key.
    pub fn up(keysym: &'a str) -> Self {
        Self {
            state: KeyState::Up,
            keysym,
            text: "",
            modifiers: Modifiers::default(),
            code: None,
        }
    }

    /// The same event with `modifiers` held.
    pub fn with_modifiers(mut self, modifiers: Modifiers) -> Self {
        self.modifiers = modifiers;
        self
    }

    /// The same event on the physical key `code`.
    pub fn with_code(mut self, code: &'a str) -> Self {
        self.code = Some(code);
        self
    }
}

/// A pointer button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PointerButton {
    Left,
    Right,
    Middle,
    Back,
    Forward,
    Other(u16),
}

impl PointerButton {
    fn freya(self) -> MouseButton {
        match self {
            Self::Left => MouseButton::Left,
            Self::Right => MouseButton::Right,
            Self::Middle => MouseButton::Middle,
            Self::Back => MouseButton::Back,
            Self::Forward => MouseButton::Forward,
            Self::Other(number) => MouseButton::Other(number),
        }
    }
}

/// What a scroll's numbers are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrollUnit {
    /// Notches of a wheel. Each is [`BINGUX_WHEEL_STEP`] logical pixels (64 by default), as in a
    /// window.
    ///
    /// [`BINGUX_WHEEL_STEP`]: freya_core::bingux_input::wheel_step
    Notches,
    /// Logical pixels of a touchpad or another smooth source.
    Pixels,
}

/// Where a scroll is in a touchpad gesture. A wheel's notches have none.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ScrollPhase {
    /// A notch of a wheel, or a scroll made by code.
    #[default]
    None,
    /// The fingers started to scroll. Carries the first delta.
    Began,
    /// The gesture goes on.
    Changed,
    /// The fingers lifted. Carries no delta (pass 0, 0).
    Ended,
    /// The system cancelled the gesture. Carries no delta.
    Cancelled,
}

/// The cursor the root wants: a CSS cursor name (`"default"`, `"pointer"`, `"text"`,
/// `"ew-resize"`), which is the cursor-shape protocol's name with `-` for `_`; and whether to
/// show it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cursor {
    pub name: &'static str,
    pub visible: bool,
}

/// A component found in a root's layout ([`EmbedRoot::components`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    /// Where it is, in logical pixels of the root.
    pub rect: Rect,
    /// Its accessible label, empty when it has none.
    pub label: String,
}

/// What changed in a frame: rectangles `[x, y, width, height]` in buffer pixels. Empty means
/// nothing changed, and there is nothing to send. The first frame, after a resize or a scale
/// change, and after [`EmbedRoot::invalidate`] is one rectangle: the whole buffer.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Damage {
    rects: Vec<[u32; 4]>,
}

impl Damage {
    /// Nothing changed.
    pub fn is_empty(&self) -> bool {
        self.rects.is_empty()
    }

    /// The changed areas, merged from the 64 x 64 tiles that differ.
    pub fn rects(&self) -> &[[u32; 4]] {
        &self.rects
    }

    /// The smallest rectangle that holds all of it.
    pub fn bounds(&self) -> Option<[u32; 4]> {
        let first = self.rects.first()?;
        let (mut left, mut top) = (first[0], first[1]);
        let (mut right, mut bottom) = (first[0] + first[2], first[1] + first[3]);
        for rect in &self.rects[1..] {
            left = left.min(rect[0]);
            top = top.min(rect[1]);
            right = right.max(rect[0] + rect[2]);
            bottom = bottom.max(rect[1] + rect[3]);
        }
        Some([left, top, right - left, bottom - top])
    }
}

/// A bingux-ui root drawn into a buffer. See the [module](self) for how a host runs one.
pub struct EmbedRoot {
    core: Core,
    /// The tokens every component of the root and of its popups reads; `None` for a popup root,
    /// which reads its opener's.
    tokens: Option<SharedTokens>,
    /// What the host says of the window the root is in; `None` for a popup root, which reads its opener's.
    flags: Option<WindowFlags>,
    open_popups: Rc<RefCell<HashSet<Token>>>,
    overlay_open: Rc<Cell<bool>>,
    /// A menu or dialog of the root's own is up and not closing ([`menus_open`](Self::menus_open)).
    overlay_showing: Rc<Cell<bool>>,
    /// What a popup root was mounted for, so it can be kept and shown again ([`reopen_popup`](Self::reopen_popup)).
    popup: Option<popup::PopupMount>,
}

impl EmbedRoot {
    /// Mounts `app` at `size` logical pixels and `scale`, as an application mounts the root of its
    /// window: inside the tokens of `appearance`, an [`OverlayHost`] and the root's keyboard
    /// navigation. `app` runs on every render of the root, like a component.
    ///
    /// Reads the interface font from the system the first time in a process (`fc-list`): do it at
    /// start-up, not in a frame.
    pub fn new<E: IntoElement>(
        app: impl Fn() -> E + 'static,
        size: (f32, f32),
        scale: f64,
        appearance: Appearance,
    ) -> Self {
        let overlay_open = Rc::new(Cell::new(false));
        let overlay_showing = Rc::new(Cell::new(false));
        let app: Rc<dyn Fn() -> Element> = Rc::new(move || app().into_element());
        let root: Rc<dyn Fn() -> Element> =
            Rc::new(move || EmbedShell { app: app.clone() }.into_element());
        let mut tokens = None;
        let mut flags = None;
        let probe = OverlayProbe {
            open: overlay_open.clone(),
            showing: overlay_showing.clone(),
        };
        let core = Core::new(root, size, scale, |runner| {
            let shared =
                runner.provide_root_context(|| SharedTokens(State::create(appearance.tokens())));
            runner.provide_root_context(|| probe);
            tokens = Some(shared);
            // A surface of the shell has the keyboard's window in front of it and fills no output until its host says so.
            flags = Some(runner.provide_root_context(|| WindowFlags {
                maximized: State::create(false),
                active: State::create(true),
            }));
        });
        Self {
            core,
            tokens,
            flags,
            open_popups: Rc::default(),
            overlay_open,
            overlay_showing,
            popup: None,
        }
    }

    /// The root of a popup the backend was asked to open: the card of a menu, submenu, dropdown
    /// or popover, in a root of its own that shares the opener's reactive state and tokens.
    /// `request` is what [`PopupBackend::open`] was given and `token` what it returned for it;
    /// the root is the card's size plus [`PopupBackend::gutter`] on each side.
    pub fn popup(request: &OpenRequest, token: Token, scale: f64) -> Self {
        popup::mount(request, token, scale)
    }

    /// Points a popup root that was kept at the next open of a menu: `request` is what [`PopupBackend::open`] was given
    /// and `token` what it returned. True when the root can show it, which it can when the request is for a popup of the
    /// same window, at the same place with the same gutter; it is then a root of that popup as [`popup`](Self::popup)
    /// makes one (it reads the same window's contexts and the new menu's content), and the next frame is the whole
    /// buffer. False leaves the root as it was. A root that is kept costs a frame buffer and a runner, and gives a
    /// menu's second open a tree that is laid out and a text engine that has shaped its labels.
    pub fn reopen_popup(&mut self, request: &OpenRequest, token: Token) -> bool {
        let Some(mount) = &self.popup else {
            return false;
        };
        if !popup::reopen(mount, request, token) {
            return false;
        }
        self.core.pointer_left();
        self.core.damage_all();
        true
    }

    /// For a popup root that was kept ([`reopen_popup`](Self::reopen_popup)) and the buffer `saved` it painted last: puts
    /// `saved` into `pixels` instead of painting again, and reports the whole buffer as damaged. `None` when the tree
    /// shows something other than it did (or `saved` is of another size): [`render`](Self::render) then.
    pub fn restore_frame(&mut self, pixels: &mut [u8], saved: &[u8]) -> Option<Damage> {
        self.core
            .restore(pixels, saved)
            .map(|rects| Damage { rects })
    }

    /// The id the host knows this root by: `Parent::Window(id)` of the popups it opens.
    pub fn id(&self) -> u64 {
        self.core.id()
    }

    /// For a popup root, the root it grew from ([`OpenRequest::window`]): the one whose state its tree reads.
    pub fn opener(&self) -> Option<u64> {
        self.popup.as_ref().and_then(|mount| mount.window)
    }

    /// Whether this is a popup root whose opener is gone. See "The popup's life" in the [module](self) docs: it draws nothing
    /// and runs nothing more, and the host drops it.
    pub fn orphaned(&self) -> bool {
        self.core.orphaned()
    }

    /// Whether the embed root `id` still exists: a popup of a root that is gone must not be asked for.
    pub fn exists(id: u64) -> bool {
        popup::window_alive(id)
    }

    /// The root's size in logical pixels.
    pub fn size(&self) -> (f32, f32) {
        self.core.size()
    }

    /// The scale: buffer pixels per logical pixel.
    pub fn scale(&self) -> f64 {
        self.core.scale()
    }

    /// The buffer's size in pixels: [`size`](Self::size) times [`scale`](Self::scale), rounded.
    pub fn pixel_size(&self) -> (u32, u32) {
        self.core.pixel_size()
    }

    /// The length in bytes of a buffer for [`render`](Self::render).
    pub fn pixel_buffer_len(&self) -> usize {
        let (width, height) = self.pixel_size();
        width as usize * height as usize * 4
    }

    /// Changes the size. The next frame is the whole buffer, at the new size
    /// ([`pixel_buffer_len`](Self::pixel_buffer_len)).
    pub fn resize(&mut self, size: (f32, f32)) {
        self.core.resize(size);
    }

    /// Changes the scale. The next frame is the whole buffer.
    pub fn set_scale(&mut self, scale: f64) {
        self.core.set_scale(scale);
    }

    /// Changes the accent, scheme, reduced motion and corner radius; every component of the root,
    /// and of the popups it opened, follows. A popup's root has no tokens of its own, it reads
    /// its opener's: for it this only draws the next frame again, once the opener has changed.
    pub fn set_appearance(&mut self, appearance: Appearance) {
        let Some(tokens) = self.tokens else {
            self.core.invalidate();
            return;
        };
        let next = appearance.tokens();
        self.core.run_in(|| {
            let mut shared = tokens.0;
            shared.set_if_modified(next);
        });
        // The corner radius is read where the frame is drawn, not from a state.
        self.core.invalidate();
    }

    /// The colour the buffer is cleared to before drawing, as premultiplied sRGB bytes. A shell
    /// surface is transparent (the default); a test that compares with an opaque capture clears
    /// to white.
    pub fn set_clear_color(&mut self, rgba: [u8; 4]) {
        // ui-lint: allow(the buffer's clear colour, not a box)
        let colour = Color::from_argb(rgba[3], rgba[0], rgba[1], rgba[2]);
        self.core.set_clear(colour);
    }

    /// Installs the backend that opens popups of this root and of the popups it opens. Install it
    /// before the first [`tick`](Self::tick): a panel decides how to draw when it renders.
    pub fn set_popup_backend(&mut self, backend: Rc<dyn PopupBackend>) {
        let installed: Rc<dyn PopupBackend> = Rc::new(popup::Tracked::new(
            backend,
            self.open_popups.clone(),
            self.core.id(),
        ));
        self.core
            .runner
            .provide_root_context(|| InstalledBackend(installed));
        self.core.invalidate();
    }

    /// Calls `wake` when something outside the host's own turn needs [`tick`](Self::tick): a task finished or a timer
    /// ran out (on any thread), or another root wrote state this root reads (a popup's row lighting its opener's).
    /// It may be called from any thread, so it should only wake the host's loop.
    ///
    /// The root calls it once and then waits for the next [`tick`](Self::tick) to ask again: tick on every wake, even
    /// when nothing seems to have changed. A root with no animation and no input never calls it, and has no
    /// [`next_frame_due`](Self::next_frame_due) either, so a host that waits for them sleeps through idle time.
    pub fn set_waker(&mut self, wake: impl Fn() + Send + Sync + 'static) {
        self.core.set_wake(Arc::new(wake));
    }

    // ----- input

    /// The pointer moved to `(x, y)`, in logical pixels of the root.
    pub fn pointer_move(&mut self, x: f32, y: f32) {
        self.core.pointer_moved(x, y);
    }

    /// A pointer button went down at `(x, y)`.
    pub fn pointer_down(&mut self, x: f32, y: f32, button: PointerButton) {
        self.core.pointer_button(x, y, button.freya(), true);
    }

    /// A pointer button went up at `(x, y)`.
    pub fn pointer_up(&mut self, x: f32, y: f32, button: PointerButton) {
        self.core.pointer_button(x, y, button.freya(), false);
    }

    /// The pointer left the root.
    pub fn leave(&mut self) {
        self.core.pointer_left();
    }

    /// A scroll at `(x, y)`. The signs are winit's and a window's: a wheel notch away from the user
    /// is `dy = +1` and moves the content down. `phase` is the touchpad gesture's, as in a
    /// window: `Ended` and `Cancelled` carry no delta.
    pub fn scroll(
        &mut self,
        x: f32,
        y: f32,
        dx: f64,
        dy: f64,
        unit: ScrollUnit,
        phase: ScrollPhase,
    ) {
        let source = match unit {
            ScrollUnit::Notches => WheelSource::Line,
            ScrollUnit::Pixels => WheelSource::Pixel,
        };
        let phase = match phase {
            ScrollPhase::None => WheelPhase::None,
            ScrollPhase::Began => WheelPhase::Began,
            ScrollPhase::Changed => WheelPhase::Changed,
            ScrollPhase::Ended => WheelPhase::Ended,
            ScrollPhase::Cancelled => WheelPhase::Cancelled,
        };
        self.core.scroll(x, y, dx, dy, source, phase);
    }

    /// A finger touched down at `(x, y)`.
    pub fn touch_down(&mut self, finger: u64, x: f32, y: f32) {
        self.core.touch(finger, x, y, TouchPhase::Started);
    }

    /// A finger moved to `(x, y)`.
    pub fn touch_move(&mut self, finger: u64, x: f32, y: f32) {
        self.core.touch(finger, x, y, TouchPhase::Moved);
    }

    /// A finger lifted at `(x, y)`.
    pub fn touch_up(&mut self, finger: u64, x: f32, y: f32) {
        self.core.touch(finger, x, y, TouchPhase::Ended);
    }

    /// The system took the finger's touch away.
    pub fn touch_cancel(&mut self, finger: u64, x: f32, y: f32) {
        self.core.touch(finger, x, y, TouchPhase::Cancelled);
    }

    /// A key went down or up. Its modifiers are also what pointer handlers read as held
    /// (Alt-click, Ctrl-click) until the next key event says otherwise: send an event for each
    /// modifier key too.
    pub fn key(&mut self, event: &KeyEvent<'_>) {
        let key = keys::map_key(event.keysym, event.text);
        let code = keys::map_code(event.code);
        let down = event.state == KeyState::Down;
        let mut modifiers = event.modifiers.freya();
        // Shift+Tab's keysym says Shift is held when the host did not hear it (see `implies_shift`). Only the press: the
        // release says what is held after it, and the live modifiers the pointer reads must not keep a Shift nothing holds.
        if down && keys::implies_shift(event.keysym) {
            modifiers |= freya::prelude::Modifiers::SHIFT;
        }
        self.core.key(down, key, code, modifiers);
    }

    /// Says whether the window the root is in fills its output (maximised or fullscreen): the window buttons of a header bar
    /// in the tree show Restore instead of Maximise while it does (`use_maximized` of a window). A root starts at false. A host
    /// that frames a window with a root of its own sets it from the window.
    pub fn set_maximized(&mut self, maximized: bool) {
        self.set_flag(|flags| flags.maximized, maximized);
    }

    /// Says whether the window the root is in is the one the user is working in (it has the keyboard): a header bar in the tree
    /// draws its title and its window buttons dimmed while it is not. A root starts at true, because a surface of the shell is
    /// drawn whether or not a window has the keyboard; a host that frames a window with a root of its own sets it from the
    /// window's focus. This is not [`focus_in`](Self::focus_in), which says the root has the keyboard.
    pub fn set_window_active(&mut self, active: bool) {
        self.set_flag(|flags| flags.active, active);
    }

    fn set_flag(&mut self, pick: impl FnOnce(&WindowFlags) -> State<bool>, value: bool) {
        let Some(flags) = &self.flags else {
            return;
        };
        let mut state = pick(flags);
        self.core.run_in(|| {
            state.set_if_modified(value);
        });
    }

    /// The root has the keyboard. (The root is never "unfocused" for what refreshes itself while its
    /// window is: a shell surface is on screen for as long as it exists.)
    pub fn focus_in(&mut self) {
        self.core.set_focused(true);
    }

    /// Whether the root was mounted while the host's font warm-up ran and is waiting for its end, which wakes it: it has built
    /// nothing yet, so a host that gives up on a root that shows nothing should not count this time.
    pub fn waits_for_fonts(&self) -> bool {
        self.core.waits_for_fonts()
    }

    /// Whether the root has built its tree and every picture in it (an icon rasterised on a worker) has landed and been drawn into
    /// it: the next [`render`](Self::render) is whole. A host that shows a root only whole (an OSD card, whose icon would
    /// otherwise appear after the card) waits for this after a [`tick`](Self::tick).
    pub fn is_whole(&self) -> bool {
        self.core.is_whole()
    }

    /// Where the pixels of each picture the root has cached are, as addresses: for the test that checks which thread made them
    /// (`tests/pixel_arena.rs`).
    #[doc(hidden)]
    pub fn picture_addresses(&self) -> Vec<usize> {
        self.core.picture_addresses()
    }

    /// The root lost the keyboard: the keys still held are released.
    pub fn focus_out(&mut self) {
        self.core.set_focused(false);
    }

    // ----- time and frames

    /// Runs what is ready at `now`: tasks and timers, animation steps, queued input, and the layout
    /// of what changed. Cheap when nothing is.
    pub fn tick(&mut self, now: Instant) {
        self.core.clock(now);
        self.core.pump();
    }

    /// Ticks until the root has been quiet for a few frames or `limit` has passed, so what a
    /// first frame waits for (icons rasterised on a worker, a font load) is in it. Blocks; call
    /// it at start-up.
    pub fn settle(&mut self, limit: Duration) {
        let end = Instant::now() + limit;
        let mut quiet = 0;
        while quiet < 3 && Instant::now() < end {
            self.core.clock(Instant::now());
            if self.core.pump() {
                quiet = 0;
            } else {
                quiet += 1;
            }
            std::thread::sleep(Duration::from_millis(4));
        }
    }

    /// When the root next needs a turn without a wake: `None` while nothing is wanted, otherwise at most 60 times a
    /// second after the last frame. A frame is wanted when something changed that it has not shown, and a turn is wanted
    /// when the last frame let an animation step and the step has not run yet: ask after [`tick`](Self::tick) and
    /// [`render`](Self::render), and sleep until this time or the next wake-up, whichever comes first.
    pub fn next_frame_due(&self) -> Option<Instant> {
        self.core.next_frame_due()
    }

    /// Draws the root into `pixels`: premultiplied RGBA8, rows packed at `width * 4` bytes, top
    /// left first ([`pixel_buffer_len`](Self::pixel_buffer_len) bytes at least). Returns what
    /// changed since the last frame, compared in 64 x 64 pixel tiles; with nothing changed `pixels`
    /// is not touched and the damage is empty. Send the picture only for a frame that has damage.
    /// `pixels` must hold what the last call left in it, except after a resize: a frame paints only what changed since the
    /// last one over what the buffer holds, and the damage is relative to it. A host that has lost the picture (a new
    /// buffer of the same size) calls [`invalidate`](Self::invalidate).
    ///
    /// Panics if `pixels` is shorter than a frame.
    pub fn render(&mut self, pixels: &mut [u8]) -> Damage {
        Damage {
            rects: self.core.render(pixels),
        }
    }

    /// The next [`render`](Self::render) reports the whole buffer: the host lost what it held.
    pub fn invalidate(&mut self) {
        self.core.invalidate();
    }

    /// Gives back the memory that only a frame painted in parts needs. A host that keeps a root it is not painting (a popup that
    /// closed) calls it: the next frame allocates what it needs again.
    pub fn release_scratch(&mut self) {
        self.core.release_scratch();
    }

    /// The boxes the last frame painted, `[left, top, right, bottom]` in pixels, or `None` when it painted all of the tree. For
    /// a test that checks a small change repaints a small part.
    #[cfg(feature = "testing")]
    pub fn last_repaint(&self) -> Option<&[[i32; 4]]> {
        self.core.repainted.as_deref()
    }

    /// What made the last frame paint what it did: the nodes that differed from the frame before, and how. For a test that
    /// looks for what grew a small change into a large repaint. It is worked out when asked for, not by every frame.
    #[cfg(feature = "testing")]
    pub fn last_repaint_report(&self) -> String {
        self.core.repaint_report()
    }

    /// Paints every frame twice, in the parts that changed and whole, and compares the two (a root of a test does this
    /// already, and `BINGUX_UI_PAINT_CHECK=1` does it for every root). A difference is said on stderr, and the whole painting
    /// is the picture. For finding a node whose picture the repaint of a changed part does not account for.
    pub fn set_paint_check(&mut self, on: bool) {
        self.core.set_paint_check(on);
    }

    /// Lets a frame that paints the whole tree of a large picture (the first one, a resize) take `slice` of the thread's CPU time
    /// at most: it paints the picture in bands, and what it has not painted when the slice has gone is painted by the next
    /// [`render`](Self::render), which reports nothing until all of the picture is painted ([`painting`](Self::painting) is true
    /// meanwhile, and [`next_frame_due`](Self::next_frame_due) says to come back at once). A host whose turns share a thread
    /// with others sets it; the default is a frame painted at once, which is what an application's window wants.
    pub fn set_paint_slice(&mut self, slice: Option<Duration>) {
        self.core.set_paint_slice(slice);
    }

    /// Whether a whole paint is part way done (see [`set_paint_slice`](Self::set_paint_slice)): `pixels` holds a part of the
    /// picture, and none of it is to be shown yet.
    pub fn painting(&self) -> bool {
        self.core.painting()
    }

    // ----- what the host reads

    /// The cursor the root wants under the pointer.
    pub fn cursor(&self) -> Cursor {
        let (icon, visible) = self.core.cursor();
        Cursor {
            name: icon.name(),
            visible,
        }
    }

    /// Whether the root wants the keyboard now: a text field has the focus, a menu or dialog is
    /// open, or a popup of it is. A host that gives a surface the keyboard only when asked
    /// (a bar) does so while this is true.
    pub fn wants_keyboard(&self) -> bool {
        freya_core::accessibility::ime::is_ime_role(self.core.focused_role())
            || self.overlay_open.get()
            || !self.open_popups.borrow().is_empty()
    }

    /// Whether a menu or dialog of the root is up: from the moment it is asked for until it starts to close (a dismissal,
    /// Escape, a chosen row). It is false while the card still fades out, so a press that comes then can open the next one. As
    /// of the root's last pump: a dismissal shows here once the root has taken a turn after it.
    pub fn menus_open(&self) -> bool {
        self.overlay_showing.get()
    }

    /// Where the components named `name` are laid out, top to bottom and left to right: each one's rectangle in logical pixels
    /// of the root and its accessible label (a window button's is what it does). A component names its root element with
    /// [`ComponentName::component`](crate::component::ComponentName::component); `HeaderBar`, `WindowControls` and
    /// `WindowControl` do. A host reads from here what only the layout knows, such as how tall the chrome of its root came out
    /// to be, instead of stating it.
    pub fn components(&self, name: &str) -> Vec<Found> {
        self.core
            .components(name)
            .into_iter()
            .map(|(area, label)| Found {
                rect: Rect {
                    x: area.min_x(),
                    y: area.min_y(),
                    width: area.width(),
                    height: area.height(),
                },
                label,
            })
            .collect()
    }

    /// What the tree asked of its window since the last call, in order.
    pub fn take_requests(&mut self) -> Vec<WindowRequest> {
        std::mem::take(&mut *self.core.link.requests.borrow_mut())
    }

    /// Where an input method's popup goes: the caret of a view that draws its own, in logical
    /// pixels of the root; `None` for the whole focused control.
    pub fn ime_area(&self) -> Option<Rect> {
        self.core.link.ime.get().map(|area| Rect {
            x: area.min_x(),
            y: area.min_y(),
            width: area.width(),
            height: area.height(),
        })
    }
}

/// What the host says of the window a root is in, as contexts the tree reads through the hooks of [`crate::host`]
/// (`use_maximized`, `use_window_active`).
#[derive(Clone, Copy)]
pub(crate) struct WindowFlags {
    pub(crate) maximized: State<bool>,
    pub(crate) active: State<bool>,
}

/// The flags of the embed root the calling component runs in; `None` in an application window.
pub(crate) fn window_flags() -> Option<WindowFlags> {
    try_consume_context::<WindowFlags>()
}

/// The root's content: tokens, fonts and the overlay host around the host's `app`.
#[derive(Clone)]
struct EmbedShell {
    app: Rc<dyn Fn() -> Element>,
}

impl PartialEq for EmbedShell {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.app, &other.app)
    }
}

impl Component for EmbedShell {
    fn render(&self) -> impl IntoElement {
        // Every root a host makes is a desktop root: a surface, a card, a menu, a titlebar. Their sizes are
        // fixed by the design and not by the width of the buffer, which is the card's and may be
        // narrower than a phone, so the host pins the regular density and a mouse for the window
        // here, once. The pin is a forced density of the root's window (`force_density`, the
        // mechanism of a device preview): the window host below this component keeps its window's
        // density in a context of its own, so a context given here alone would reach only what this
        // component builds, and every component of the app, a `Screen` and its header among them,
        // would read the class the host derives from the width of the buffer. A popup root takes it
        // from its opener's contexts, so a menu card reads it too.
        let density = use_hook(|| {
            let window = Platform::get().current_window();
            crate::style::force_density(
                window.id,
                Some((
                    crate::style::SizeClass::Regular,
                    crate::style::PointerKind::Mouse,
                )),
            );
            crate::style::window_density(window.id)
        });
        use_provide_context(move || density);
        // The buffer is laid over the desktop: the window has no backdrop of its own to paint in it.
        use_provide_context(|| crate::window::ClearBackdrop);
        let shared = use_consume::<SharedTokens>();
        let _ = crate::theme::bridge_tokens(shared);
        rect()
            .expanded()
            .font_family(crate::theme::font_family())
            .child(OverlayHost::new((self.app)()))
    }
}

// ----- what `crate::host` finds out about a root by its window id

/// Hands `request` to the root with window id `window`. `Err` gives it back when there is no
/// such root: the window is not an embed root.
pub(crate) fn deliver(window: u64, request: WindowRequest) -> Result<(), WindowRequest> {
    match core::link_of(window) {
        Some(link) => {
            link.requests.borrow_mut().push(request);
            Ok(())
        }
        None => Err(request),
    }
}

/// Whether `window` is the id of an embed root.
#[cfg(all(test, feature = "testing"))]
pub(crate) fn is_root(window: u64) -> bool {
    core::link_of(window).is_some()
}

/// Asks the host of root `window` to close its surface. False when it is not an embed root.
pub(crate) fn close(window: u64) -> bool {
    deliver(window, WindowRequest::Close).is_ok()
}

/// Records where `window`'s input method popup goes. False when it is not an embed root.
pub(crate) fn set_ime_area(window: u64, area: Option<torin::prelude::Area>) -> bool {
    match core::link_of(window) {
        Some(link) => {
            link.ime.set(area);
            true
        }
        None => false,
    }
}

/// Asks that the next frame of root `window` paint its whole tree. False when it is not an embed root.
pub(crate) fn repaint(window: u64) -> bool {
    match core::link_of(window) {
        Some(link) => {
            link.repaint.set(true);
            true
        }
        None => false,
    }
}
