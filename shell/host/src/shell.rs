//! The shell runtime: surfaces on every output, popups over them, and the loop that paints only what changed.
//!
//! [`Shell`] owns a [`Stage`] and everything the plugin put on it. It is a state machine with no clock and no threads of its
//! own: the caller says what time it is ([`Shell::pump`]) and asks when to come back ([`Shell::next_wake`]). The plugin
//! entry point ([`crate::start`]) wires that to Gnoblin's timers; the contract tests call it with a made-up clock.
//!
//! The rules it keeps:
//!
//! - **One buffer node per surface per output**, made when the output appears, moved when it moves, resized when it resizes
//!   or changes scale, and destroyed when it goes. A burst of output changes is waited out for [`SETTLE`] before the nodes
//!   are touched, as the wallpaper plugin does, because a mode switch moves, resizes and rescales at once.
//! - **Space is reserved** with `desks.reserve`, summed over this plugin's surfaces per output.
//! - **A frame is painted only when something asked for one**: input arrived, the content's `next_frame_due` passed, it was
//!   woken from another thread, or its size or scale changed. The picture is written only with damage.
//! - **A content can be mounted on a node under any node of the tree** ([`Handle::mount`]): the titlebar of a window the
//!   compositor frames is a buffer node under the window. The shell makes the node, paints the content into it, follows its scale,
//!   and gives it the pointer; the plugin places it and says how big it is.
//! - **A popup is a buffer node over an outside-click catcher** at the overlay band. It takes the keyboard (and, if it asks,
//!   the keyboard grab) when it opens and gives both back when the last popup closes, only if they are still its own.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::content::{Attach, Content, Cursor, Damage, Frame, Input};
use crate::curve::Curve;
use crate::input::InputState;
use crate::inset::Insets;
use crate::late_waker::LateWaker;
use crate::look::{Caps, Look};
use crate::place::{self, Align, Anchor, Edge, Margin, Rect, Side, Size};
use crate::probe;
use crate::stage::{
    Event, GrabId, GrabScope, Level, Nid, NodeEvent, OutputInfo, Picture, Stage, Timed, Val,
};
use crate::timing::{self, Over, Painted, Part, Timing};

/// How long a burst of output changes is waited out before the nodes follow it.
pub const SETTLE: Duration = Duration::from_millis(30);

/// How long past its motion a closing popup waits for the compositor's `track_ended` before it is removed anyway.
const CLOSE_GRACE: Duration = Duration::from_millis(250);

/// How much later than the turn's instant a content's frame may be due and still be painted in that turn. A content that is
/// animating answers [`Content::next_frame_due`] with "now", read when the shell asks, which is after the turn began: against the
/// turn's own instant that frame is never due, and the content waited for some other event to turn (a badge that fades in stayed at
/// 0 until the pointer moved). A frame 2 ms early is not seen; a frame that never comes is.
const DUE_SLACK: Duration = Duration::from_millis(2);
/// How long after a refused picture the first try again is, and the longest wait between tries (it doubles).
const RETRY_FIRST: Duration = Duration::from_millis(50);
const RETRY_LAST: Duration = Duration::from_secs(1);

/// The most damage rectangles one write carries (`BUFFER_MAX_DAMAGE`).
const MOST_DAMAGE: usize = 64;

/// How many times one pump lets requests and paints feed each other before it gives up and leaves the rest for the next.
const MOST_ROUNDS: usize = 4;

/// A layer of the compositor's stack, from the wallpaper to the overlay.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Band {
    /// Over a wallpaper client, under everything else.
    Background,
    /// Over the `bottom` layer-shell surfaces.
    Bottom,
    /// With the windows.
    Normal,
    /// Over the windows: bars and docks. A fullscreen window covers this band on its output, so a surface here is not shown over
    /// a video or a game; the surfaces of a bar or a dock choose this band and nothing else.
    Top,
    /// Over every bar and over a fullscreen window: popups, the OSD, modal cards.
    Overlay,
}

impl Band {
    /// The name the `band` property takes.
    pub fn name(self) -> &'static str {
        match self {
            Self::Background => "background",
            Self::Bottom => "bottom",
            Self::Normal => "normal",
            Self::Top => "top",
            Self::Overlay => "overlay",
        }
    }
}

/// Which outputs a surface appears on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outputs {
    /// Every enabled output.
    All,
    /// The primary output, else the first enabled one.
    Primary,
}

/// A surface: a piece of the shell that has one buffer node on each output it appears on.
#[derive(Clone, Debug)]
pub struct SurfaceSpec {
    /// The node's name; the output's connector is added, so each node's name is its own.
    pub name: String,
    /// The layer.
    pub band: Band,
    /// The edges it sticks to.
    pub anchor: Anchor,
    /// Its size; a side of 0 stretches between the anchored edges.
    pub size: Size,
    /// The gap to the anchored edges.
    pub margin: Margin,
    /// The edge along which it reserves room (bars and docks), if any.
    pub exclusive: Option<Edge>,
    /// Corners, shadows, borders and the blur behind it.
    pub look: Look,
    /// Whether it takes pointer and touch input.
    pub input: bool,
    /// Where it appears.
    pub outputs: Outputs,
    /// Whether it is a picture over the whole output that moves as one (a wallpaper): the host makes a `frame` for it, a node
    /// at the output's rectangle that clips what it holds, in it a `layer` that [`Handle::animate`] and [`Handle::zoom`] play
    /// on (so a zoom never spills onto the next output), and in that one buffer node per tile. A picture over the tree's
    /// limits (8192 pixels on a side, 32 MiB) is cut into tiles at full resolution; the factory is called for each tile, with
    /// its piece of the output in [`Attach::tile`]. Used with an `anchor` on all four edges and a `size` of 0.
    pub cover: bool,
    /// Whether it draws. A surface that does not is a click catcher: its picture is one transparent pixel stretched over the
    /// node, so it costs no memory, and its content hears the input and never renders.
    pub draws: bool,
    /// A frame that clips the node to its output less this margin: a surface that slides in from past the edge of its place (a
    /// sidebar) never shows beyond it. The frame is a group at that rectangle with the node in it; the node's place is written
    /// in the frame's own pixels. [`Attach::origin`] stays in global pixels. It is chosen when the surface is made: it may
    /// change but not appear or go (see [`Handle::set_surface_clip`]).
    pub clip: Option<Margin>,
    /// Whether the surface keeps to the remaining desktop area: it is laid out in its output less what [`Handle::set_output_insets`]
    /// says is covered (a bar narrower beside a sidebar, a dock or a card centred in what is left), with its anchor, size and margin
    /// read in that area. Its room reserved with the compositor does not change.
    pub inset: bool,
}

impl SurfaceSpec {
    /// A surface with no look, no margin and no reserved room, on every output, taking input.
    pub fn new(name: &str, band: Band, anchor: Anchor, size: Size) -> Self {
        Self {
            name: name.to_owned(),
            band,
            anchor,
            size,
            margin: Margin::default(),
            exclusive: None,
            look: Look::default(),
            input: true,
            outputs: Outputs::All,
            cover: false,
            draws: true,
            clip: None,
            inset: false,
        }
    }
}

/// A surface's identity.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SurfaceId(pub u32);

/// A popup's identity, chosen when it is opened.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PopupId(pub u32);

/// A mounted content's identity, chosen when it is mounted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MountId(pub u32);

/// Where a content is mounted: a `buffer` node under a node the compositor or another plugin owns, which the shell makes, sizes
/// and paints. A window's titlebar is one.
pub struct MountSpec {
    /// The node's name, which the shell scopes to the plugin.
    pub name: String,
    /// The node it goes under: any node of the tree.
    pub parent: Nid,
    /// The content's size in logical pixels. [`Handle::resize_mount`] changes it.
    pub size: (f64, f64),
    /// Properties written before the node is inserted: what places it in its parent (`placement`, `x`, `y`).
    pub set: Vec<(&'static str, Val)>,
    /// Called once, in the host's turn, with the node when it is in the tree: what a plugin needs to write other properties
    /// of it later (`visible`).
    pub on_node: Option<Rc<dyn Fn(Nid)>>,
}

impl MountSpec {
    /// A mount of `size` under `parent`.
    pub fn new(name: &str, parent: Nid, size: (f64, f64)) -> Self {
        Self {
            name: name.to_owned(),
            parent,
            size,
            set: Vec::new(),
            on_node: None,
        }
    }
}

/// A motion of a popup's node when it opens or closes.
///
/// The opening starts when the popup's first picture reaches the compositor, not when the popup is made: a popup whose first
/// frame takes longer to draw than the motion lasts (a loaded machine, a cold start) still shows the whole of it. Until then
/// the node is invisible, at the start of the motion.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PopupMotion {
    /// How long it takes, in seconds.
    pub seconds: f64,
    /// The curve of the fade and the slide.
    pub curve: Curve,
    /// How far, in logical pixels, the popup slides: it starts this far toward its anchor and ends in place.
    pub slide: f64,
    /// How long and along which curve it fades out when it closes, when that is not how it opened.
    pub close: Option<(f64, Curve)>,
}

impl PopupMotion {
    /// The duration and curve of the fade out.
    pub fn closing(&self) -> (f64, Curve) {
        self.close.unwrap_or((self.seconds, self.curve))
    }
}

/// How a free card (a toast) comes in: it is made `slide_x` px to the right of its place and part transparent, and plays into
/// its place and to full opacity when its first picture reaches the compositor, as a [`PopupMotion`] does, so a card that takes a
/// while to draw still plays all of it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Entrance {
    /// How far to the right of its place the card starts, in logical pixels.
    pub slide_x: f64,
    /// The opacity it starts at; it ends at 1.
    pub from_opacity: f64,
    /// How long the slide and the fade take, in seconds.
    pub seconds: f64,
    /// The curve of both.
    pub curve: Curve,
}

/// A live picture of a window inside a card: a `view` node of the window, scaled to fit `rect`. The compositor draws it, so
/// it stays current and sharp on every output; the card's own pixels are under it, and fading the card fades it too.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WindowView {
    /// The window's node.
    pub window: Nid,
    /// How much of the window is shown: its width and height in logical pixels from its top left.
    pub size: (f64, f64),
    /// Where the picture goes, in the card's own logical pixels. The window is scaled by `rect.width / size.0`.
    pub rect: Rect,
    /// The corner radius of the picture, in the card's pixels.
    pub radius: f64,
}

/// What a popup tells its opener, when the opener is not the plugin's own code (a toolkit root that asked for it).
#[derive(Clone, Default)]
pub struct Hooks {
    /// Called when the popup is up.
    pub on_open: Option<Rc<dyn Fn()>>,
    /// Called once the compositor has given the popup the keyboard: a key pressed from then on is heard by the popup. A popup
    /// that does not take the keyboard never gets it, and nor does one that closes first or whose keyboard the compositor did
    /// not give (the host writes the focus again, and logs it when that fails too). Taking the keyboard is a write, which waits
    /// behind the transaction in flight and may be refused, so a key sent right after `on_open` may still reach whatever had the
    /// keyboard before.
    pub on_keyboard: Option<Rc<dyn Fn()>>,
    /// Called when the user dismissed it (an outside click), so the opener can close its menu. The popup is closed too.
    pub on_dismiss: Option<Rc<dyn Fn()>>,
    /// Called once the popup is gone, however it ended: its opener closed it, the user dismissed it, its output went, or the
    /// compositor removed its node. The opener drops what it holds for the popup. It runs in the host's turn: it may ask the
    /// [`Handle`] for more, and may open the popup again if it should still be up.
    pub on_close: Option<Rc<dyn Fn()>>,
}

impl std::fmt::Debug for Hooks {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Hooks")
            .field("on_open", &self.on_open.is_some())
            .field("on_keyboard", &self.on_keyboard.is_some())
            .field("on_dismiss", &self.on_dismiss.is_some())
            .field("on_close", &self.on_close.is_some())
            .finish()
    }
}

/// A popup: a card over the shell, opened from a rectangle.
#[derive(Clone, Debug)]
pub struct PopupSpec {
    /// The node's name.
    pub name: String,
    /// What it opens from, in global logical pixels.
    pub anchor: Rect,
    /// Its size in logical pixels.
    pub size: (f64, f64),
    /// The side of the anchor it opens on first.
    pub side: Side,
    /// How it lines up with the anchor.
    pub align: Align,
    /// The gap to the anchor.
    pub gap: f64,
    /// Corners, shadows, borders and the blur behind it.
    pub look: Look,
    /// How it appears and goes, if it moves.
    pub motion: Option<PopupMotion>,
    /// The scale it starts at when it opens, and grows from to 1 along `motion`'s time and curve. The card itself is scaled,
    /// about the point of its own edge it hangs from (its `pivot_x` and `pivot_y`, see [`popup_pivot`]): the edge it opens from
    /// stays put in every frame, whatever height the card takes while it grows. It needs `motion`.
    pub zoom_from: Option<f64>,
    /// The point of the card the scale is about, as fractions of its size (`ShellPopup.revealOriginX` and `revealOriginY`): `(0.5, 0.0)`
    /// is the middle of its top edge, `(0.0, 0.0)` its top left corner, `(0.5, 1.0)` the middle of its bottom edge. `None` takes the
    /// edge it hangs from ([`popup_pivot`]). Only used with `zoom_from`.
    pub zoom_origin: Option<(f64, f64)>,
    /// Whether Escape closes it (after its content has heard the key).
    pub close_on_escape: bool,
    /// Whether it takes the keyboard.
    pub keyboard: bool,
    /// Whether it takes the keyboard grab, so that no window or shortcut hears a key while it is open.
    pub grab: bool,
    /// The popup it opened from: closing that closes this.
    pub parent: Option<PopupId>,
    /// Exactly where it goes, in global logical pixels, when the opener has already placed it. `side`, `align` and
    /// `gap` are then not used.
    pub rect: Option<Rect>,
    /// The node whose content hears the keys this popup's node gets: the opener keeps the keyboard.
    pub key_target: Option<Nid>,
    /// Calls back into the opener.
    pub hooks: Hooks,
    /// Whether it is a free card rather than a menu: it floats over the shell with nothing under it, so a click beside it
    /// reaches the windows beneath, and it never takes the grab or Escape, takes the keyboard only if `keyboard` says so (a
    /// dialog), is not closed by an outside click or by [`Handle::close_all_popups`], and keeps its place while menus open and
    /// close. A toast is one. A free card is
    /// moved and animated by [`Handle::set_popup_number`] and [`Handle::animate_popup`].
    pub free: bool,
    /// Whether the pointer reaches it. A card that only shows something (a tooltip) sets this to `false`, and the pointer
    /// goes through it to what is beneath.
    pub input: bool,
    /// A free card's clip, in global logical pixels: the card sits in a clipping group of its own at this rectangle, so
    /// nothing of it shows outside (a toast sliding in from past the edge of its output, a stack scrolled under its
    /// viewport). The rectangle should lie within one output. [`Handle::set_popup_clip`] changes it; a card's `x` and `y`
    /// stay in global pixels. Without it a free card is cut to its output.
    pub clip: Option<Rect>,
    /// How a free card comes in (see [`Entrance`]). Ignored for a card that is not free.
    pub entrance: Option<Entrance>,
    /// Live pictures of windows drawn inside the card, over its pixels (a window switcher's thumbnails).
    pub views: Vec<WindowView>,
    /// Whether an outside click closes it on the press rather than the release, as `ShellPopup.qml:177-181` does
    /// (`onPressed: root.visible = false`). The release is what the host waits for by default, so the click does not reach a
    /// window under the catcher; a popup that sets this leaves that to the compositor's grab.
    pub dismiss_on_press: bool,
}

impl PopupSpec {
    /// A popup of `size` below `anchor`, aligned to its start, with no motion, that takes the keyboard and closes on Escape.
    pub fn new(name: &str, anchor: Rect, size: (f64, f64)) -> Self {
        Self {
            name: name.to_owned(),
            anchor,
            size,
            side: Side::Below,
            align: Align::Start,
            gap: 0.0,
            look: Look::default(),
            motion: None,
            zoom_from: None,
            zoom_origin: None,
            close_on_escape: true,
            keyboard: true,
            grab: false,
            parent: None,
            rect: None,
            key_target: None,
            hooks: Hooks::default(),
            free: false,
            input: true,
            views: Vec::new(),
            clip: None,
            entrance: None,
            dismiss_on_press: false,
        }
    }
}

/// A compositor-side motion of one numeric property of a node.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Motion {
    /// The property (`opacity`, `x`, `y`, `width`, `height`, `corner_radius`).
    pub property: &'static str,
    /// Where it ends.
    pub to: f64,
    /// How long it takes, in seconds.
    pub seconds: f64,
    /// How long it waits before it starts.
    pub delay: f64,
    /// The curve.
    pub curve: Curve,
}

/// A compositor-side zoom of a node: its scale goes from `from` to `to` about the node's pivot (`pivot_x` and `pivot_y`, the
/// middle of the node until they are set).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Zoom {
    /// The scale it starts at, written at once.
    pub from: f64,
    /// The scale it ends at.
    pub to: f64,
    /// How long it takes, in seconds.
    pub seconds: f64,
    /// How long it waits before it starts.
    pub delay: f64,
    /// The curve.
    pub curve: Curve,
}

/// Wakes the shell from another thread: a task finished and a content has something to paint.
#[derive(Clone)]
pub struct Waker {
    flag: Arc<AtomicBool>,
    notify: Arc<dyn Fn() + Send + Sync>,
}

impl Waker {
    /// Asks the shell for a turn. Cheap, and safe from any thread.
    pub fn wake(&self) {
        if !self.flag.swap(true, Ordering::AcqRel) {
            (self.notify)();
        }
    }
}

/// What an opener makes a popup with in the host's turn: its spec and its content, or nothing to cancel it.
type PopupBuild = Box<dyn FnOnce() -> Option<(PopupSpec, Box<dyn Content>)>>;

/// What a content asks of the host.
enum Request {
    OpenPopup {
        id: PopupId,
        spec: Box<PopupSpec>,
        content: Box<dyn Content>,
    },
    ClosePopup(PopupId),
    CloseAllPopups,
    Mount {
        id: MountId,
        spec: Box<MountSpec>,
        content: Box<dyn Content>,
    },
    ResizeMount {
        id: MountId,
        size: (f64, f64),
    },
    Unmount(MountId),
    /// A popup whose surface and content `build` makes, in the host's turn: for an opener (a toolkit's popup backend)
    /// that must not build the popup's root inside the call that asked for it.
    OpenPopupWith {
        id: PopupId,
        build: PopupBuild,
    },
    ResizePopup {
        id: PopupId,
        size: (f64, f64),
    },
    PopupViews {
        id: PopupId,
        views: Vec<WindowView>,
    },
    Animate {
        node: Nid,
        motion: Motion,
    },
    SetLook {
        node: Nid,
        look: Look,
    },
    SetZone {
        surface: SurfaceId,
        zone: Option<u32>,
    },
    SetSurface {
        surface: SurfaceId,
        size: Option<Size>,
        margin: Option<Margin>,
    },
    SurfaceOffset {
        surface: SurfaceId,
        offset: (f64, f64),
    },
    SurfaceAnchor {
        surface: SurfaceId,
        anchor: Anchor,
    },
    SurfaceClip {
        surface: SurfaceId,
        clip: Margin,
    },
    SurfaceVisible {
        surface: SurfaceId,
        visible: bool,
    },
    SurfaceExclusive {
        surface: SurfaceId,
        edge: Option<Edge>,
    },
    OutputInsets {
        connector: String,
    },
    GrabPointer(Nid),
    GrabPopupPointer(PopupId),
    ReleasePointer,
    Repaint(Nid),
    Set {
        node: Nid,
        property: &'static str,
        value: f64,
    },
    Zoom {
        node: Nid,
        zoom: Zoom,
    },
    Raise(Nid),
    SetScale {
        node: Nid,
        scale: f64,
    },
    PopupNumber {
        id: PopupId,
        property: &'static str,
        value: f64,
    },
    PopupVisible {
        id: PopupId,
        visible: bool,
    },
    FocusPopup(PopupId),
    PopupAnimate {
        id: PopupId,
        motion: Motion,
    },
    PopupClip {
        id: PopupId,
        rect: Rect,
    },
}

impl Request {
    /// The name a turn line gives the time of serving this request (`requests_by=`).
    fn kind(&self) -> &'static str {
        match self {
            Self::OpenPopup { .. } => "OpenPopup",
            Self::ClosePopup(_) => "ClosePopup",
            Self::CloseAllPopups => "CloseAllPopups",
            Self::Mount { .. } => "Mount",
            Self::ResizeMount { .. } => "ResizeMount",
            Self::Unmount(_) => "Unmount",
            Self::OpenPopupWith { .. } => "OpenPopupWith",
            Self::ResizePopup { .. } => "ResizePopup",
            Self::PopupViews { .. } => "PopupViews",
            Self::Animate { .. } => "Animate",
            Self::SetLook { .. } => "SetLook",
            Self::SetZone { .. } => "SetZone",
            Self::SetSurface { .. } => "SetSurface",
            Self::SurfaceOffset { .. } => "SurfaceOffset",
            Self::SurfaceAnchor { .. } => "SurfaceAnchor",
            Self::SurfaceClip { .. } => "SurfaceClip",
            Self::SurfaceVisible { .. } => "SurfaceVisible",
            Self::SurfaceExclusive { .. } => "SurfaceExclusive",
            Self::OutputInsets { .. } => "OutputInsets",
            Self::GrabPointer(_) => "GrabPointer",
            Self::GrabPopupPointer(_) => "GrabPopupPointer",
            Self::ReleasePointer => "ReleasePointer",
            Self::Repaint(_) => "Repaint",
            Self::Set { .. } => "Set",
            Self::Zoom { .. } => "Zoom",
            Self::Raise(_) => "Raise",
            Self::SetScale { .. } => "SetScale",
            Self::PopupNumber { .. } => "PopupNumber",
            Self::PopupAnimate { .. } => "PopupAnimate",
            Self::PopupClip { .. } => "PopupClip",
            Self::PopupVisible { .. } => "PopupVisible",
            Self::FocusPopup(_) => "FocusPopup",
        }
    }
}

/// Clears the flag that says a turn was asked for, when the turn that serves the queue ends or unwinds.
struct Served(Arc<AtomicBool>);

impl Drop for Served {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// The flag a queued request sets and the call that asks the plugin thread for a turn.
type QueueWake = (Arc<AtomicBool>, Arc<dyn Fn() + Send + Sync>);

struct Queue {
    requests: Vec<Request>,
    next_popup: u32,
    next_mount: u32,
    /// Asks the plugin thread for a turn when a request is queued outside one (from a timer or an event callback): the flag
    /// coalesces asks and the shell clears it when it has served the queue.
    wake: Option<QueueWake>,
    /// The outputs as the shell last read them, for [`Handle::output`].
    outputs: Vec<OutputInfo>,
    /// What each output has covered, by connector, for [`Handle::output_insets`].
    insets: BTreeMap<String, Insets>,
    /// The time (`CLOCK_MONOTONIC` microseconds) at which a content queued each popup that is not open yet, by popup id: the
    /// `shell-popup` trace line reports how long the request waited.
    asked: BTreeMap<u32, u64>,
}

/// The way from a content back to the host. Clone it freely; it is for the plugin thread.
#[derive(Clone)]
pub struct Handle {
    queue: Rc<RefCell<Queue>>,
    caps: Rc<std::cell::Cell<Caps>>,
}

impl std::fmt::Debug for Handle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Handle")
    }
}

impl Handle {
    fn new() -> Self {
        Self {
            queue: Rc::new(RefCell::new(Queue {
                requests: Vec::new(),
                next_popup: 1,
                next_mount: 1,
                wake: None,
                outputs: Vec::new(),
                insets: BTreeMap::new(),
                asked: BTreeMap::new(),
            })),
            caps: Rc::new(std::cell::Cell::new(Caps::default())),
        }
    }

    /// What the renderer draws and whether the user asked for reduced motion, as the shell read it at its start (all
    /// false until then): a plugin that opens cards from events reads it to choose its motion and its flat palette.
    pub fn caps(&self) -> Caps {
        self.caps.get()
    }

    fn push(&self, request: Request) {
        let wake = {
            let mut queue = self.queue.borrow_mut();
            queue.requests.push(request);
            queue.wake.clone()
        };
        if let Some((asked, notify)) = wake
            && !asked.swap(true, Ordering::AcqRel)
        {
            notify();
        }
    }

    /// Opens a popup drawn by `content`; it appears in the host's next turn. The id is for [`Handle::close_popup`].
    pub fn open_popup(&self, spec: PopupSpec, content: Box<dyn Content>) -> PopupId {
        let id = {
            let mut queue = self.queue.borrow_mut();
            let id = PopupId(queue.next_popup);
            queue.next_popup += 1;
            queue.asked.insert(id.0, timing::mono_us());
            id
        };
        self.push(Request::OpenPopup {
            id,
            spec: Box::new(spec),
            content,
        });
        id
    }

    /// As [`open_popup`](Self::open_popup), but `build` makes the spec and the content in the host's next turn, not now.
    /// `build` returns `None` when the popup is not to be opened.
    pub fn open_popup_with(
        &self,
        build: impl FnOnce() -> Option<(PopupSpec, Box<dyn Content>)> + 'static,
    ) -> PopupId {
        let id = {
            let mut queue = self.queue.borrow_mut();
            let id = PopupId(queue.next_popup);
            queue.next_popup += 1;
            queue.asked.insert(id.0, timing::mono_us());
            id
        };
        self.push(Request::OpenPopupWith {
            id,
            build: Box::new(build),
        });
        id
    }

    /// Mounts `content` on a node under `spec.parent`; it appears in the host's next turn. The id is for
    /// [`resize_mount`](Self::resize_mount) and [`unmount`](Self::unmount). The node goes with its parent when the parent goes.
    pub fn mount(&self, spec: MountSpec, content: Box<dyn Content>) -> MountId {
        let id = {
            let mut queue = self.queue.borrow_mut();
            let id = MountId(queue.next_mount);
            queue.next_mount += 1;
            id
        };
        self.push(Request::Mount {
            id,
            spec: Box::new(spec),
            content,
        });
        id
    }

    /// Gives a mounted content a new size, in logical pixels: its node and its picture follow.
    pub fn resize_mount(&self, id: MountId, size: (f64, f64)) {
        self.push(Request::ResizeMount { id, size });
    }

    /// Takes a mounted content and its node away.
    pub fn unmount(&self, id: MountId) {
        self.push(Request::Unmount(id));
    }

    /// The output named `connector` as it is now: its size and scale change with a mode or scale change, which a content made
    /// before it cannot see in the [`Attach`](crate::Attach) it was given.
    pub fn output(&self, connector: &str) -> Option<OutputInfo> {
        self.queue
            .borrow()
            .outputs
            .iter()
            .find(|output| output.connector == connector)
            .cloned()
    }

    /// Gives a popup's card a new size, in logical pixels.
    pub fn resize_popup(&self, id: PopupId, size: (f64, f64)) {
        self.push(Request::ResizePopup { id, size });
    }

    /// Replaces the window views of an open popup: its old views go and the new ones are made.
    pub fn set_popup_views(&self, id: PopupId, views: Vec<WindowView>) {
        self.push(Request::PopupViews { id, views });
    }

    /// Closes a popup and the popups opened from it.
    pub fn close_popup(&self, id: PopupId) {
        self.push(Request::ClosePopup(id));
    }

    /// Closes every popup.
    pub fn close_all_popups(&self) {
        self.push(Request::CloseAllPopups);
    }

    /// Plays a compositor-side motion on a node: a bar sliding in, an OSD fading out.
    pub fn animate(&self, node: Nid, motion: Motion) {
        self.push(Request::Animate { node, motion });
    }

    /// Replaces a node's corners and effects.
    pub fn set_look(&self, node: Nid, look: Look) {
        self.push(Request::SetLook { node, look });
    }

    /// Overrides the room a surface reserves (a dock that hides reserves 0); `None` goes back to what its size says.
    pub fn set_reserved(&self, surface: SurfaceId, zone: Option<u32>) {
        self.push(Request::SetZone { surface, zone });
    }

    /// Gives a surface a new size and margin, on every output it is on: a dock whose width follows its tiles, or one aligned
    /// to the other side. `None` leaves that part as it is. The node moves and resizes, its picture is made again for the new
    /// size, and the room it reserves follows.
    pub fn set_surface(&self, surface: SurfaceId, size: Option<Size>, margin: Option<Margin>) {
        self.push(Request::SetSurface {
            surface,
            size,
            margin,
        });
    }

    /// Moves a surface's nodes by `offset` logical pixels from the place its anchor, size and margin give, on every output it
    /// is on, at once. Nothing is made again and no picture is drawn, so it is the way to slide a surface frame by frame. The
    /// room it reserves is not changed: ask for that with [`set_reserved`](Self::set_reserved).
    pub fn set_surface_offset(&self, surface: SurfaceId, offset: (f64, f64)) {
        self.push(Request::SurfaceOffset { surface, offset });
    }

    /// Anchors a surface to other edges, on every output it is on (a sidebar that changes edge). The node moves and resizes as
    /// [`set_surface`](Self::set_surface) says.
    pub fn set_surface_anchor(&self, surface: SurfaceId, anchor: Anchor) {
        self.push(Request::SurfaceAnchor { surface, anchor });
    }

    /// Changes the margin of the frame that clips a surface made with [`SurfaceSpec::clip`] (a sidebar on another edge clips
    /// below the bar instead of at the output's edge). A surface made without a frame has none to change.
    pub fn set_surface_clip(&self, surface: SurfaceId, clip: Margin) {
        self.push(Request::SurfaceClip { surface, clip });
    }

    /// Shows or hides a surface on every output it is on: a hidden surface is neither drawn nor hit (the node's `visible`). The
    /// surface keeps its content, so what it was showing is there when it comes back. A surface made while hidden starts hidden.
    pub fn set_surface_visible(&self, surface: SurfaceId, visible: bool) {
        self.push(Request::SurfaceVisible { surface, visible });
    }

    /// Chooses the edge a surface reserves room along (`None`: none), on every output it is on. The room is
    /// [`set_reserved`](Self::set_reserved)'s, or what the surface's size says.
    pub fn set_surface_exclusive(&self, surface: SurfaceId, edge: Option<Edge>) {
        self.push(Request::SurfaceExclusive { surface, edge });
    }

    /// Tells the host how much of the output `connector` is covered at each side: the surfaces made with
    /// [`SurfaceSpec::inset`] move into what is left. Nothing is made again; the nodes move and the contents are told their new
    /// size.
    pub fn set_output_insets(&self, connector: &str, insets: Insets) {
        {
            let mut queue = self.queue.borrow_mut();
            if queue.insets.get(connector).copied().unwrap_or_default() == insets {
                return;
            }
            if insets.none() {
                queue.insets.remove(connector);
            } else {
                queue.insets.insert(connector.to_owned(), insets);
            }
        }
        self.push(Request::OutputInsets {
            connector: connector.to_owned(),
        });
    }

    /// What is covered on the output `connector` now ([`set_output_insets`](Self::set_output_insets)); nothing before the first
    /// report.
    pub fn output_insets(&self, connector: &str) -> Insets {
        self.queue
            .borrow()
            .insets
            .get(connector)
            .copied()
            .unwrap_or_default()
    }

    /// Takes the pointer for `node`'s content until [`release_pointer`](Self::release_pointer): while a button is held on a
    /// surface and the pointer leaves it (a tile dragged out of its dock), the content goes on hearing the pointer's motion and
    /// the release, in the node's own coordinates, which then lie outside it. Without it the content stops hearing the pointer
    /// at the edge of its node. One grab at a time on the seat; a request made while the seat's pointer is taken is logged and
    /// dropped.
    pub fn grab_pointer(&self, node: Nid) {
        self.push(Request::GrabPointer(node));
    }

    /// As [`grab_pointer`](Self::grab_pointer), for the content of a popup: an app dragged out of a card goes on being heard
    /// where the card ends. Nothing happens when the popup is not open.
    pub fn grab_popup_pointer(&self, id: PopupId) {
        self.push(Request::GrabPopupPointer(id));
    }

    /// Gives the pointer back (see [`grab_pointer`](Self::grab_pointer)). Nothing happens when it is not held.
    pub fn release_pointer(&self) {
        self.push(Request::ReleasePointer);
    }

    /// Asks for a paint of the content on `node` in the host's next turn, as if input had arrived.
    pub fn repaint(&self, node: Nid) {
        self.push(Request::Repaint(node));
    }

    /// Writes a number to a property of a node at once (`opacity`): the start of a [`Motion`] or a [`Zoom`].
    pub fn set_number(&self, node: Nid, property: &'static str, value: f64) {
        self.push(Request::Set {
            node,
            property,
            value,
        });
    }

    /// Plays a [`Zoom`] on a node: its scale, about the middle of the node, along the curve.
    pub fn zoom(&self, node: Nid, zoom: Zoom) {
        self.push(Request::Zoom { node, zoom });
    }

    /// Brings a node over the others of its band: a wallpaper's new layer goes over the one it replaces.
    pub fn raise(&self, node: Nid) {
        self.push(Request::Raise(node));
    }

    /// Writes the scale of a node at once, the same on both axes, about the middle of the node.
    pub fn set_scale(&self, node: Nid, scale: f64) {
        self.push(Request::SetScale { node, scale });
    }

    /// Writes a number to a property of a popup's node at once. `x` and `y` are in global logical pixels, as
    /// [`PopupSpec::rect`] is; the popup's rectangle follows.
    pub fn set_popup_number(&self, id: PopupId, property: &'static str, value: f64) {
        self.push(Request::PopupNumber {
            id,
            property,
            value,
        });
    }

    /// Moves the keyboard to the popup `id`, another popup of the same plugin (a toolbar's Tab reaches its close card). It keeps
    /// the keyboard while it is open, even if it does not take the keyboard of its own accord; the topmost popup that does
    /// has it again when it closes. Does nothing for a popup that is gone.
    pub fn focus_popup(&self, id: PopupId) {
        self.push(Request::FocusPopup(id));
    }

    /// Shows or hides a popup: a hidden popup is neither drawn nor hit, and keeps its content and its place (the node's
    /// `visible`). Does nothing for a popup that is gone.
    pub fn set_popup_visible(&self, id: PopupId, visible: bool) {
        self.push(Request::PopupVisible { id, visible });
    }

    /// Plays a [`Motion`] on a popup's node. `x` and `y` are in global logical pixels, as [`PopupSpec::rect`] is.
    pub fn animate_popup(&self, id: PopupId, motion: Motion) {
        self.push(Request::PopupAnimate { id, motion });
    }

    /// Moves and resizes the clip of a free card (see [`PopupSpec::clip`]). When only its size changes the card does not
    /// move; when its origin changes the card is written again at its place, which ends a motion that is playing on it.
    pub fn set_popup_clip(&self, id: PopupId, rect: Rect) {
        self.push(Request::PopupClip { id, rect });
    }
}

/// Makes a surface's content for one output.
pub type Factory = Box<dyn FnMut(&Attach) -> Box<dyn Content>>;

/// What a pane owes the compositor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Owed {
    /// Nothing: its picture is current.
    Nothing,
    /// A frame: input, a request, the schedule or a wake asked for one; the content says what changed.
    Frame,
    /// All of its picture: it is new, or its size or scale changed, or the last write failed.
    Whole,
}

/// One node that shows a content.
struct Pane {
    content: Box<dyn Content>,
    /// The scale the node asked for, before the tree's limits cut the picture's.
    requested: f64,
    /// The scale of the picture, after the tree's limits.
    scale: f64,
    frame: Frame,
    owed: Owed,
    label: String,
    /// Whether the content draws. A pane that does not keeps a one pixel picture and is never rendered.
    draws: bool,
    /// The size in logical pixels it was last sized for.
    logical: (f64, f64),
    /// Whether this pane's frame was left to the next turn because the turn had used its slice before drawing it: a pane waits
    /// once, so a content whose every tick is dear still gets its frames.
    rested: bool,
}

impl Pane {
    /// Asks for a frame, unless a whole picture is owed already.
    fn ask(&mut self) {
        if self.owed == Owed::Nothing {
            self.owed = Owed::Frame;
        }
    }
}

/// One buffer node of a cover surface: a piece of the output's picture.
struct Tile {
    node: Nid,
    /// Its place in the output's own logical pixels.
    rect: Rect,
}

struct Slot {
    /// The surface's node in its band: its buffer node, or a cover surface's frame.
    node: Nid,
    /// A cover surface's layer, the node its motion is played on.
    layer: Option<Nid>,
    /// The frame that clips a surface with [`SurfaceSpec::clip`], with the output rectangle it was last placed at; the node
    /// is in it.
    frame: Option<(Nid, Rect)>,
    /// A cover surface's buffer nodes.
    tiles: Vec<Tile>,
    rect: Rect,
    /// The scale the output composes at (`OutputInfo::scale`), last seen.
    output_scale: f64,
    /// The output as the content last heard of it ([`Content::output_changed`]).
    output: OutputInfo,
}

struct SurfaceState {
    id: SurfaceId,
    spec: SurfaceSpec,
    factory: Factory,
    slots: BTreeMap<Nid, Slot>,
    zone: Option<u32>,
    /// How far the surface's nodes are from the place its anchor, size and margin give: a sidebar part way through its slide.
    offset: (f64, f64),
    /// Whether the surface is shown.
    visible: bool,
}

/// Where a popup is in its life.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Open,
    /// Fading out, waiting for the compositor's `track_ended` or a deadline; it takes no input.
    Closing,
}

struct PopupState {
    id: PopupId,
    /// The card's buffer node: its picture, its input and its fade. The card's place, the slide and the zoom are written on it
    /// too: there is no group around it.
    node: Nid,
    output: Nid,
    spec: Box<PopupSpec>,
    rect: Rect,
    /// The origin of the clipping group the card sits in, in global pixels: `x` and `y` are written relative to it.
    clip_origin: Option<(f64, f64)>,
    /// The clipping group, if the card has one.
    wrapper: Option<Nid>,
    phase: Phase,
    /// The opening motion, until the first picture is written and it starts.
    opening: Option<Opening>,
    /// The nodes of its window views (a holder and its view for each), made after the popup's node.
    views: Vec<Nid>,
    /// A size [`Handle::resize_popup`] asked for, not yet written to the node: it goes out in the transaction of the first picture
    /// of that size, so the compositor never stretches the picture of the old size over the new one.
    size_pending: bool,
    /// Whether `x` or `y` was asked for while the size waited: they go out with it.
    place_pending: bool,
    /// Whether a timed move of `x` or of `y` was started while the size waited: the pending place must not write that axis again
    /// (it would end the move at once, at the place the move is going to).
    moving: (bool, bool),
}

/// What a popup plays when its first picture is written: the fade, the slide into place and the zoom.
struct Opening {
    motion: PopupMotion,
    /// The scale it grows from, about the card's pivot.
    zoom: Option<f64>,
    /// Where the card comes to rest, in its layer's coordinates, when it slides into place.
    y: Option<f64>,
    /// For a free card's entrance: where its `x` comes to rest (in its layer's coordinates), and how it gets there.
    entrance: Option<(Entrance, f64)>,
}

impl PopupState {
    fn is_open(&self) -> bool {
        self.phase == Phase::Open
    }
}

/// The catcher of one output: a group at the overlay band with a transparent buffer over the whole output, under the popups.
struct Layer {
    group: Nid,
    catcher: Nid,
    rect: Rect,
    /// Whether the catcher takes input: only while a card of it is open. A layer whose cards are all fading out stays in the
    /// tree until the last one has gone, and lets every click through to what is under it meanwhile.
    catching: bool,
}

/// The group of the free cards of one output: a plain group at the overlay band at the output's rectangle, with no catcher in it.
struct Cards {
    group: Nid,
    rect: Rect,
}

/// Whether the popups hold the keyboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Keyboard {
    /// The keyboard is where the user or a window left it.
    Free,
    /// A popup's node has it; `before` is where it was, to give it back. `answer` is what the compositor has said of the write.
    Held {
        before: Option<Nid>,
        holder: Nid,
        answer: Answer,
    },
}

/// What the compositor has said of the write that gave a popup the keyboard. A write is a request: it waits behind the transaction
/// in flight, and the compositor may refuse it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Answer {
    /// Not answered yet. `token` names the request to the stage, and `again` counts the times the focus was written again.
    Awaited { token: u64, again: u8 },
    /// The seat's focus is the holder's node, as the compositor holds it.
    Held,
    /// The compositor did not hold the focus after the host wrote it again, or the stage could not ask.
    Missing,
}

/// What the popups hold of the seat.
struct Focus {
    keyboard: Keyboard,
    grab: Option<(GrabId, Nid)>,
    /// The pointer a content asked to keep ([`Handle::grab_pointer`]).
    pointer: Option<(GrabId, Nid)>,
    /// The surfaces whose contents wanted the keyboard when the shell last looked: a change gives the seat's focus a new look,
    /// as an input does, so a surface that comes to want it with no input (a sidebar that opened) has it.
    wanting: Vec<Nid>,
    /// The token of the next [`Stage::when_answered`].
    next_token: u64,
    /// The popup a plugin asked to hold the keyboard ([`Handle::focus_popup`]): while it is open it is the one that has it,
    /// whether or not it takes the keyboard of its own accord.
    preferred: Option<Nid>,
}

/// How many times the host writes a popup's keyboard focus again when the compositor answered the write without holding it.
const KEYBOARD_ATTEMPTS: u8 = 3;

enum Deadline {
    Remove(PopupId),
}

/// The shell.
pub struct Shell<S: Stage> {
    stage: S,
    handle: Handle,
    caps: Caps,
    started: bool,
    surfaces: Vec<SurfaceState>,
    next_surface: u32,
    panes: BTreeMap<Nid, Pane>,
    /// The node of each mounted content.
    mounts: BTreeMap<MountId, Nid>,
    popups: Vec<PopupState>,
    layers: BTreeMap<Nid, Layer>,
    cards: BTreeMap<Nid, Cards>,
    outputs: Vec<OutputInfo>,
    reserved: BTreeMap<Nid, [u32; 4]>,
    settle: Option<Instant>,
    input: InputState,
    hover: Option<Nid>,
    /// The buttons pressed on a catcher or on a card's cut corner since the popups opened: a release dismisses the popups only if
    /// its press was seen here. The press that opened a menu (a right click that asks for the window menu, held for longer than
    /// the card takes to appear) ends over the catcher, and its release is not a click outside.
    pressed_outside: BTreeSet<u64>,
    cursor: Option<Cursor>,
    focus: Focus,
    deadlines: Vec<(Instant, Deadline)>,
    /// How many times each cover surface has been made on each output: a node made again must not be named as the last one was.
    incarnations: BTreeMap<(SurfaceId, Nid), u32>,
    woken: Arc<AtomicBool>,
    /// Set when a request was queued and a turn asked for; cleared at the end of the turn that serves it.
    asked: Arc<AtomicBool>,
    notify: Arc<dyn Fn() + Send + Sync>,
    timing: Timing,
    /// A pane was left owed a picture because its turn was used up: the next turn is due at once.
    deferred: bool,
    /// When to try again to write a picture the compositor refused, and how long the last wait was: a card whose picture is owed
    /// must not wait for something else to wake the shell.
    retry_at: Option<Instant>,
    retry_wait: Duration,
    /// The pixels of pictures written so far in this turn (all its rounds).
    turn_pixels: u64,
    /// The turns taken so far, in the trace lines that say what was written in which turn.
    turn: u64,
    on_wake: Option<Box<dyn FnMut()>>,
}

impl<S: Stage> Shell<S> {
    /// A shell over `stage`, with nothing on it. Add surfaces, then [`start`](Self::start).
    pub fn new(stage: S) -> Self {
        Self {
            stage,
            handle: Handle::new(),
            caps: Caps::default(),
            started: false,
            surfaces: Vec::new(),
            next_surface: 1,
            panes: BTreeMap::new(),
            mounts: BTreeMap::new(),
            popups: Vec::new(),
            layers: BTreeMap::new(),
            cards: BTreeMap::new(),
            outputs: Vec::new(),
            reserved: BTreeMap::new(),
            settle: None,
            input: InputState::default(),
            hover: None,
            pressed_outside: BTreeSet::new(),
            cursor: None,
            focus: Focus {
                keyboard: Keyboard::Free,
                grab: None,
                pointer: None,
                wanting: Vec::new(),
                next_token: 0,
                preferred: None,
            },
            deadlines: Vec::new(),
            incarnations: BTreeMap::new(),
            woken: Arc::new(AtomicBool::new(false)),
            asked: Arc::new(AtomicBool::new(false)),
            notify: Arc::new(|| {}),
            timing: Timing::default(),
            deferred: false,
            retry_at: None,
            retry_wait: Duration::ZERO,
            turn_pixels: 0,
            turn: 0,
            on_wake: None,
        }
    }

    /// Sets the CPU time a turn may take before it is logged as a slow turn (`timing::BUDGET`, or `BINGUX_SHELL_TURN_BUDGET_MS`).
    pub fn set_turn_budget(&mut self, budget: Duration) {
        self.timing.set_budget(budget);
    }

    /// Sets the CPU time a picture write may take for each million pixels before it is logged as a slow write.
    pub fn set_write_budget(&mut self, ms_per_mpx: f64) {
        self.timing.set_write_budget(ms_per_mpx);
    }

    /// The way back to the host, for contents.
    pub fn handle(&self) -> Handle {
        self.handle.clone()
    }

    /// The stage, for the tree reads and writes a plugin makes itself.
    pub fn stage(&mut self) -> &mut S {
        &mut self.stage
    }

    /// What the renderer draws.
    pub fn caps(&self) -> Caps {
        self.caps
    }

    /// Says what to do when a [`Waker`] wakes the shell from another thread: schedule a turn on the plugin thread.
    pub fn set_notify(&mut self, notify: Arc<dyn Fn() + Send + Sync>) {
        self.handle.queue.borrow_mut().wake = Some((Arc::clone(&self.asked), Arc::clone(&notify)));
        self.notify = notify;
    }

    /// A waker for tasks that finish off the plugin thread.
    pub fn waker(&self) -> Waker {
        Waker {
            flag: Arc::clone(&self.woken),
            notify: Arc::clone(&self.notify),
        }
    }

    /// Ties a [`LateWaker`] to this shell. Only the first binding of a waker counts.
    pub fn bind(&self, late: &LateWaker) {
        late.bind(self.waker());
    }

    /// Runs `handler` on the plugin thread at the start of each turn that a [`Waker`] asked for, before the contents are asked
    /// to paint: the place a plugin takes what its other threads made.
    pub fn on_wake(&mut self, handler: impl FnMut() + 'static) {
        self.on_wake = Some(Box::new(handler));
    }

    /// Adds a surface. Its nodes appear on every output it is for, now if the shell has started, else at [`start`](Self::start).
    pub fn add_surface(&mut self, spec: SurfaceSpec, factory: Factory) -> SurfaceId {
        let id = SurfaceId(self.next_surface);
        self.next_surface += 1;
        self.surfaces.push(SurfaceState {
            id,
            spec,
            factory,
            slots: BTreeMap::new(),
            zone: None,
            offset: (0.0, 0.0),
            visible: true,
        });
        if self.started {
            self.reconcile();
        }
        id
    }

    /// Reads what the renderer can draw and starts the shell: the surfaces are put on the outputs, and the first picture made, in
    /// the turns that follow, not in this call. The caller is the plugin's entry, which every plugin that loads after it waits
    /// for, so it does nothing but read the renderer's capabilities and ask for a turn (`settle` is due at once); a caller that
    /// has no loop of its own takes the turns.
    pub fn start(&mut self, now: Instant) {
        self.caps = Caps::read(&mut self.stage);
        self.handle.caps.set(self.caps);
        self.started = true;
        self.settle = Some(now);
    }

    /// The open popups, outermost first, that are not on their way out.
    pub fn open_popups(&self) -> Vec<PopupId> {
        self.popups
            .iter()
            .filter(|popup| popup.is_open())
            .map(|popup| popup.id)
            .collect()
    }

    /// The node of a surface on an output: its buffer node, or a cover surface's frame.
    pub fn surface_node(&self, surface: SurfaceId, output: Nid) -> Option<Nid> {
        self.surfaces
            .iter()
            .find(|s| s.id == surface)?
            .slots
            .get(&output)
            .map(|slot| slot.node)
    }

    /// The layer of a cover surface on an output, the node its motion is played on.
    pub fn surface_layer(&self, surface: SurfaceId, output: Nid) -> Option<Nid> {
        self.surfaces
            .iter()
            .find(|s| s.id == surface)?
            .slots
            .get(&output)?
            .layer
    }

    /// The buffer nodes of a cover surface on an output, one per tile, with each tile's place in the output's own logical
    /// pixels.
    pub fn surface_tiles(&self, surface: SurfaceId, output: Nid) -> Vec<(Nid, Rect)> {
        self.surfaces
            .iter()
            .find(|s| s.id == surface)
            .and_then(|s| s.slots.get(&output))
            .map(|slot| {
                slot.tiles
                    .iter()
                    .map(|tile| (tile.node, tile.rect))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The node of a popup.
    pub fn popup_node(&self, popup: PopupId) -> Option<Nid> {
        self.popups.iter().find(|p| p.id == popup).map(|p| p.node)
    }

    /// The rectangle of a popup, in global logical pixels.
    pub fn popup_rect(&self, popup: PopupId) -> Option<Rect> {
        self.popups.iter().find(|p| p.id == popup).map(|p| p.rect)
    }

    // ---- the turn ---------------------------------------------------------------------------------------------------

    /// Takes one turn at `now`: reads what the compositor sent, runs what is due, serves the contents' requests and paints
    /// what asked for a frame.
    pub fn pump(&mut self, now: Instant) {
        if !self.started {
            return;
        }
        self.timing.begin();
        self.turn += 1;
        self.turn_pixels = 0;
        // A panic in a content's turn unwinds out of here (the compositor catches it and delivers the next event). The flag is
        // cleared then too: left set, no request queued afterwards would ask the plugin thread for a turn again.
        let _served = Served(Arc::clone(&self.asked));
        self.pump_rounds(now);
        if let Some((over, line)) = self.timing.end() {
            match over {
                Over::Turn => {
                    let budget = self.timing.budget().as_micros();
                    self.log(
                        Level::Warn,
                        &format!(
                            "shell: slow turn (budget {budget} us of cpu, writes apart): {line}"
                        ),
                    );
                }
                Over::Write => self.log(
                    Level::Warn,
                    &format!(
                        "shell: slow write ({} ms of cpu for each million pixels at most): {line}",
                        timing::WRITE_MS_PER_MPX
                    ),
                ),
                Over::Nothing => self.log(Level::Info, &format!("shell-turn {line}")),
            }
        }
    }

    fn pump_rounds(&mut self, now: Instant) {
        if self.woken.swap(false, Ordering::AcqRel) {
            if let Some(handler) = self.on_wake.as_mut() {
                handler();
            }
            for pane in self.panes.values_mut() {
                pane.ask();
            }
        }
        if self.retry_at.is_some_and(|at| at <= now) {
            self.retry_at = None;
        }
        // What a content that animates is told of the refresh (`pace::thread_refresh`), so that it asks for a frame once a refresh
        // and not once a 60th.
        crate::pace::set_thread_refresh(self.stage.pace().and_then(|pace| pace.refresh()));
        for round in 0..MOST_ROUNDS {
            let began = Instant::now();
            let events = self.stage.take_events();
            let mut busy = !events.is_empty();
            for event in events {
                self.event(event, now);
            }
            self.timing.part(Part::Events, began);
            if self.settle.is_some_and(|due| due <= now) {
                let began = Instant::now();
                self.settle = None;
                self.reconcile();
                busy = true;
                self.timing.part(Part::Reconcile, began);
                // Making the surfaces took the turn's slice: their first frames are the next turn's.
                if self.timing.elapsed() >= timing::SLICE {
                    self.deferred = true;
                    break;
                }
            }
            let began = Instant::now();
            for (node, input) in self.input.due_repeats(now) {
                self.deliver(node, &input);
                busy = true;
            }
            self.run_deadlines(now);
            self.timing.part(Part::Deadlines, began);
            let began = Instant::now();
            busy |= self.serve_requests(now);
            self.timing.part(Part::Requests, began);
            busy |= self.paint(now, round == 0);
            let wanting: Vec<Nid> = self
                .panes
                .iter()
                .filter(|(_, pane)| pane.content.wants_keyboard())
                .map(|(node, _)| *node)
                .collect();
            if wanting != self.focus.wanting {
                self.focus.wanting = wanting;
                self.refocus();
                busy = true;
            }
            // A frame was left to the next turn: the thread goes back to the other plugins first.
            if !busy || self.deferred {
                break;
            }
        }
    }

    /// When the shell next needs a turn without anything arriving: the end of a settle wait, a key repeat, a content's next
    /// frame or a closing popup's deadline. `None` when everything is still.
    pub fn next_wake(&self) -> Option<Instant> {
        let mut wake = self.settle;
        if self.deferred {
            wake = Some(Instant::now());
        }
        if let Some(at) = self.retry_at {
            wake = Some(wake.map_or(at, |current| current.min(at)));
        }
        let mut sooner = |at: Option<Instant>| {
            if let Some(at) = at {
                wake = Some(wake.map_or(at, |current| current.min(at)));
            }
        };
        sooner(self.input.next_repeat());
        for (at, _) in &self.deadlines {
            sooner(Some(*at));
        }
        // A frame the host paints by its own timer is moved to the start of a refresh, so it is shown by the next one and not
        // by whichever the timer fell in.
        let pace = self.stage.pace();
        let now = Instant::now();
        for pane in self.panes.values() {
            sooner(match (pane.content.next_frame_due(), &pace) {
                (Some(due), Some(pace)) => Some(pace.align(due, now)),
                (due, _) => due,
            });
        }
        wake
    }

    fn log(&mut self, level: Level, message: &str) {
        self.stage.log(level, message);
    }

    fn event(&mut self, event: Event, now: Instant) {
        match event {
            Event::Outputs => {
                self.settle.get_or_insert(now + SETTLE);
            }
            Event::BufferScale(node) => {
                if self.mounts.values().any(|mounted| *mounted == node) {
                    // A mounted content has no output to wait out a burst of changes for: it follows its node's scale.
                    let scale = self.scale_of(node, 1.0);
                    if let Some(pane) = self.panes.get_mut(&node)
                        && (pane.requested - scale).abs() > 1e-9
                    {
                        let size = pane.logical;
                        configure(pane, size, scale, &self.caps);
                    }
                } else if self.panes.contains_key(&node) {
                    self.settle.get_or_insert(now + SETTLE);
                }
            }
            Event::NodeGone(node) => self.node_gone(node, now),
            Event::Answered(token) => self.keyboard_answered(token),
            Event::TrackEnded {
                node,
                property,
                completed,
            } => {
                if let Some(pane) = self.panes.get_mut(&node) {
                    pane.content.motion_ended(&property, completed);
                }
                if property == "opacity" && completed {
                    let closing = self
                        .popups
                        .iter()
                        .find(|p| p.node == node && !p.is_open())
                        .map(|p| p.id);
                    if let Some(id) = closing {
                        self.finish_close(id);
                    }
                }
            }
            Event::Node(event) => {
                if self
                    .layers
                    .values()
                    .any(|layer| layer.catcher == event.node)
                {
                    self.outside_click(&event, now);
                    return;
                }
                // A press where a card's rounded corner cuts the card away is outside it: the compositor hit-tests the node's whole
                // rectangle, and a menu that opens with its corner at the pointer would take the next click at the same place.
                if self.on_cut_corner(&event) {
                    self.outside_click(&event, now);
                    return;
                }
                let Some(input) = self.input.map(&event, now) else {
                    return;
                };
                if self.timing.every()
                    && let Input::PointerButton {
                        button, pressed, ..
                    } = &input
                {
                    self.stage.log(
                        Level::Info,
                        &format!(
                            "shell-input turn={} mono_us={} node={} button={button:?} pressed={pressed}",
                            self.turn,
                            timing::mono_us(),
                            event.node.0
                        ),
                    );
                }
                // The opener keeps the keyboard: a popup's keys go to the content it names.
                let target = match input {
                    Input::Key { .. } => self
                        .popups
                        .iter()
                        .find(|p| p.node == event.node)
                        .and_then(|p| p.spec.key_target),
                    _ => None,
                };
                self.deliver(target.unwrap_or(event.node), &input);
                if let Input::Key {
                    key,
                    pressed: true,
                    repeat: false,
                    ..
                } = &input
                    && key == "Escape"
                {
                    self.escape(event.node, now);
                }
            }
        }
    }

    /// A node the shell made is no longer in the tree (the compositor removed it, or it went with its parent). Nothing is written
    /// to it again, and what it was part of is settled once:
    ///
    /// - a surface's slot (its node, its layer or a tile) is given up whole and made again at the next settle, with a new node and a
    ///   new content, because a surface exists on every output it asks for;
    /// - a popup is closed, with the popups opened from it, as it is when its time is up: it was a one-time thing, and its opener
    ///   hears nothing more of it;
    /// - a popup layer or the group of the free cards takes its popups with it.
    fn node_gone(&mut self, node: Nid, now: Instant) {
        let layer = self
            .layers
            .iter()
            .find(|(_, layer)| layer.group == node || layer.catcher == node)
            .map(|(output, _)| (*output, false));
        let cards = self
            .cards
            .iter()
            .find(|(_, cards)| cards.group == node)
            .map(|(output, _)| (*output, true));
        if let Some((output, free)) = layer.or(cards) {
            self.log(
                Level::Warn,
                "shell: the node the popups sit in left the tree; they are closed",
            );
            if free {
                if let Some(cards) = self.cards.remove(&output) {
                    let _ = self.stage.destroy(cards.group);
                }
            } else if let Some(layer) = self.layers.remove(&output) {
                let _ = self.stage.destroy(layer.group);
                let _ = self.stage.destroy(layer.catcher);
            }
            let inside: Vec<PopupId> = self
                .popups
                .iter()
                .filter(|p| p.output == output && p.spec.free == free)
                .map(|p| p.id)
                .collect();
            for id in inside {
                self.finish_close(id);
            }
            return;
        }
        if let Some(popup) = self
            .popups
            .iter()
            .find(|p| p.node == node || p.wrapper == Some(node))
        {
            let (id, name) = (popup.id, popup.spec.name.clone());
            self.log(
                Level::Warn,
                &format!("shell: the node of popup {name} left the tree; it is closed"),
            );
            let mut closing = vec![id];
            while let Some(next) = closing.pop() {
                closing.extend(
                    self.popups
                        .iter()
                        .filter(|p| p.spec.parent == Some(next))
                        .map(|p| p.id),
                );
                self.finish_close(next);
            }
            return;
        }
        if let Some(popup) = self.popups.iter_mut().find(|p| p.views.contains(&node)) {
            popup.views.retain(|view| *view != node);
            return;
        }
        for index in 0..self.surfaces.len() {
            let hit = self.surfaces[index]
                .slots
                .iter()
                .find(|(_, slot)| {
                    slot.node == node
                        || slot.layer == Some(node)
                        || slot.frame.is_some_and(|(frame, _)| frame == node)
                        || slot.tiles.iter().any(|tile| tile.node == node)
                })
                .map(|(output, _)| *output);
            let Some(output) = hit else {
                continue;
            };
            let name = self.surfaces[index].spec.name.clone();
            if let Some(slot) = self.surfaces[index].slots.remove(&output) {
                self.drop_slot(slot);
            }
            self.log(
                Level::Warn,
                &format!("shell: a node of {name} left the tree; it is made again"),
            );
            self.settle.get_or_insert(now + SETTLE);
            return;
        }
        if self.panes.contains_key(&node) {
            self.mounts.retain(|_, mounted| *mounted != node);
            self.drop_pane(node);
        }
    }

    /// Escape on a popup's node closes it, after its content heard the key.
    fn escape(&mut self, node: Nid, now: Instant) {
        let target = self
            .popups
            .iter()
            .rev()
            .find(|p| p.node == node && p.is_open() && p.spec.close_on_escape);
        if let Some(popup) = target {
            let id = popup.id;
            self.close_popup(id, now);
        }
    }

    /// Whether a press or release of `event` is on a menu card at a point its corners cut away: inside the node's rectangle, outside
    /// the rounded shape the card is drawn in. A free card (a toast) has no outside click and is left alone.
    fn on_cut_corner(&self, event: &NodeEvent) -> bool {
        if !matches!(event.kind.as_str(), "press" | "release") {
            return false;
        }
        let Some(popup) = self
            .popups
            .iter()
            .find(|p| p.node == event.node && p.is_open() && !p.spec.free)
        else {
            return false;
        };
        let (width, height) = (popup.rect.width, popup.rect.height);
        let radius = popup.spec.look.radius.min(width / 2.0).min(height / 2.0);
        if radius <= 0.0 {
            return false;
        }
        let centre = |at: f64, extent: f64| {
            if at < radius {
                Some(radius)
            } else if at > extent - radius {
                Some(extent - radius)
            } else {
                None
            }
        };
        match (centre(event.x, width), centre(event.y, height)) {
            (Some(cx), Some(cy)) => (event.x - cx).hypot(event.y - cy) > radius,
            _ => false,
        }
    }

    /// A press or release outside every card: a click outside is a press and its release, so the release dismisses the popups only
    /// when the press came here too.
    fn outside_click(&mut self, event: &NodeEvent, now: Instant) {
        match event.kind.as_str() {
            "press"
                if self
                    .popups
                    .iter()
                    .any(|p| p.is_open() && p.spec.dismiss_on_press) =>
            {
                self.dismiss_all(now);
            }
            "press" => {
                self.pressed_outside.insert(event.button);
            }
            "release" if self.pressed_outside.remove(&event.button) => {
                self.dismiss_all(now);
            }
            _ => {}
        }
    }

    /// The user dismissed the popups (a click outside them): tells each opener, then closes them.
    fn dismiss_all(&mut self, now: Instant) {
        let hooks: Vec<Rc<dyn Fn()>> = self
            .popups
            .iter()
            .filter(|p| p.is_open() && !p.spec.free)
            .filter_map(|p| p.spec.hooks.on_dismiss.clone())
            .collect();
        for hook in hooks {
            hook();
        }
        self.close_all_popups(now);
    }

    /// Gives a popup's card a new size: its node, its picture and its content follow.
    fn resize_popup(&mut self, id: PopupId, size: (f64, f64)) {
        let Some(popup) = self.popups.iter_mut().find(|p| p.id == id && p.is_open()) else {
            return;
        };
        let size = (size.0.round(), size.1.round());
        if (popup.rect.width, popup.rect.height) == size {
            return;
        }
        popup.rect.width = size.0;
        popup.rect.height = size.1;
        let (node, rect) = (popup.node, popup.rect);
        let Some(pane) = self.panes.get_mut(&node) else {
            return;
        };
        let scale = pane.requested;
        configure(pane, (rect.width, rect.height), scale, &self.caps);
        if pane.draws {
            // The node takes the new size with the picture drawn for it (`paint`): written now, the compositor would show the
            // picture of the old size stretched over the new one until the new picture came, which is a frame when the turn is
            // short and several when the content is slow to draw it.
            popup.size_pending = true;
        } else {
            self.write_popup_size(id);
        }
    }

    /// Writes a popup's size, as it is now, to its card.
    fn write_popup_size(&mut self, id: PopupId) {
        let Some(popup) = self.popups.iter_mut().find(|p| p.id == id) else {
            return;
        };
        popup.size_pending = false;
        let (node, rect) = (popup.node, popup.rect);
        for (property, value) in [("width", rect.width), ("height", rect.height)] {
            if let Err(error) = self.stage.set(node, property, Val::Num(value)) {
                self.log(
                    Level::Warn,
                    &format!("shell: a popup could not be resized: {error}"),
                );
            }
        }
        if self.timing.every() {
            self.stage.log(
                Level::Info,
                &format!(
                    "shell-write turn={} mono_us={} node={} size={}x{}",
                    self.turn,
                    timing::mono_us(),
                    node.0,
                    rect.width,
                    rect.height
                ),
            );
        }
    }

    /// The panes whose content shares state with `node`'s: the popups made for it, and, for a popup, its opener and the
    /// opener's other popups.
    fn related_panes(&self, node: Nid) -> Vec<Nid> {
        let opener = self
            .popups
            .iter()
            .find(|popup| popup.node == node)
            .and_then(|popup| popup.spec.key_target)
            .unwrap_or(node);
        let mut related: Vec<Nid> = self
            .popups
            .iter()
            .filter(|popup| popup.is_open() && popup.spec.key_target == Some(opener))
            .map(|popup| popup.node)
            .collect();
        related.push(opener);
        related.retain(|other| *other != node);
        related
    }

    /// Hands an input to the content of `node` and keeps the hover and the cursor.
    fn deliver(&mut self, node: Nid, input: &Input) {
        let Some(pane) = self.panes.get_mut(&node) else {
            return;
        };
        pane.content.input(input);
        pane.ask();
        let wanted = pane.content.cursor();
        // A popup an opener made shares its state with the opener: what one heard may change what the other draws.
        for related in self.related_panes(node) {
            if let Some(pane) = self.panes.get_mut(&related) {
                pane.ask();
            }
        }
        match input {
            Input::PointerEnter { .. } => {
                self.hover = Some(node);
                self.show_cursor(wanted);
            }
            Input::PointerLeave => {
                if self.hover == Some(node) {
                    self.hover = None;
                    self.cursor = None;
                    if let Err(error) = self.stage.set_cursor("") {
                        self.log(
                            Level::Warn,
                            &format!("shell: the cursor could not be given back: {error}"),
                        );
                    }
                }
            }
            _ => {
                if self.hover == Some(node) {
                    self.show_cursor(wanted);
                }
            }
        }
        if matches!(
            input,
            Input::PointerButton { .. } | Input::Key { .. } | Input::Touch { .. }
        ) {
            // A click may have focused a text field, or closed what had the keyboard.
            self.refocus();
        }
        // A press on a surface that holds the keyboard after the user went to a window: the surface asks for it back, as a
        // click on a toolkit window does.
        if matches!(
            input,
            Input::PointerButton { pressed: true, .. }
                | Input::Touch {
                    phase: crate::content::TouchPhase::Down,
                    ..
                }
        ) && let Keyboard::Held { before, holder, .. } = self.focus.keyboard
            && holder == node
            && self.stage.focus() != Some(node)
            && self
                .panes
                .get(&node)
                .is_some_and(|pane| pane.content.wants_keyboard())
        {
            self.take_keyboard(node, before);
        }
    }

    fn show_cursor(&mut self, wanted: Cursor) {
        if self.cursor == Some(wanted) {
            return;
        }
        self.cursor = Some(wanted);
        if let Err(error) = self.stage.set_cursor(wanted.shape()) {
            self.log(
                Level::Warn,
                &format!("shell: the cursor could not be set: {error}"),
            );
        }
    }

    // ---- surfaces ---------------------------------------------------------------------------------------------------

    /// Brings the nodes in line with the outputs: makes, moves, resizes and removes.
    fn reconcile(&mut self) {
        let outputs = match self.stage.outputs() {
            Ok(outputs) => outputs,
            Err(error) => {
                self.log(
                    Level::Warn,
                    &format!("shell: the outputs could not be read: {error}"),
                );
                return;
            }
        };
        self.handle.queue.borrow_mut().outputs.clone_from(&outputs);
        self.outputs = outputs;
        let live: Vec<OutputInfo> = self
            .outputs
            .iter()
            .filter(|o| o.enabled && o.width > 0.0 && o.height > 0.0)
            .cloned()
            .collect();
        for index in 0..self.surfaces.len() {
            let wanted: Vec<OutputInfo> = match self.surfaces[index].spec.outputs {
                Outputs::All => live.clone(),
                Outputs::Primary => live
                    .iter()
                    .find(|o| o.primary)
                    .or_else(|| live.first())
                    .cloned()
                    .into_iter()
                    .collect(),
            };
            let gone: Vec<Nid> = self.surfaces[index]
                .slots
                .keys()
                .copied()
                .filter(|output| !wanted.iter().any(|o| o.id == *output))
                .collect();
            for output in gone {
                if let Some(slot) = self.surfaces[index].slots.remove(&output) {
                    self.drop_slot(slot);
                }
            }
            for output in &wanted {
                self.ensure_slot(index, output);
            }
        }
        // A popup whose output went has nowhere to be.
        let orphans: Vec<PopupId> = self
            .popups
            .iter()
            .filter(|p| !live.iter().any(|o| o.id == p.output))
            .map(|p| p.id)
            .collect();
        for id in orphans {
            self.finish_close(id);
        }
        self.reserve(&live);
        self.fit_layers(&live);
    }

    fn ensure_slot(&mut self, index: usize, output: &OutputInfo) {
        let (spec_anchor, spec_size, spec_margin) = {
            let spec = &self.surfaces[index].spec;
            (spec.anchor, spec.size, spec.margin)
        };
        let (inset, output_rect) = (
            self.surfaces[index].spec.inset,
            Rect::new(output.x, output.y, output.width, output.height),
        );
        let area = if inset {
            self.handle
                .output_insets(&output.connector)
                .area(output_rect)
        } else {
            output_rect
        };
        let rect = place::place(spec_anchor, spec_size, spec_margin, area);
        if self.surfaces[index].spec.cover {
            self.ensure_cover(index, output, rect);
            return;
        }
        let (clip, offset) = {
            let state = &self.surfaces[index];
            (state.spec.clip, state.offset)
        };
        let whole = frame_rect(clip, output);
        let local = shifted(rect, clip.map(|_| (whole.x, whole.y)), offset);
        if let Some(slot) = self.surfaces[index].slots.get(&output.id) {
            let node = slot.node;
            let frame = slot.frame;
            let moved = slot.rect != rect;
            let rescaled = (slot.output_scale - output.scale).abs() > f64::EPSILON;
            let changed = slot.output != *output;
            let mut frame_moved = false;
            if let Some((frame, placed)) = frame
                && placed != whole
            {
                self.place_node(frame, whole);
                frame_moved = true;
                if let Some(slot) = self.surfaces[index].slots.get_mut(&output.id) {
                    slot.frame = Some((frame, whole));
                }
            }
            if moved || frame_moved {
                self.place_node(node, local);
            }
            let scale = self.scale_of(node, output.scale);
            if let Some(slot) = self.surfaces[index].slots.get_mut(&output.id) {
                slot.rect = rect;
                slot.output_scale = output.scale;
                slot.output.clone_from(output);
            }
            if let Some(pane) = self.panes.get_mut(&node) {
                if moved || rescaled || (pane.requested - scale).abs() > 1e-9 {
                    configure(pane, (rect.width, rect.height), scale, &self.caps);
                }
                if changed {
                    pane.content.output_changed(output);
                    pane.ask();
                }
            }
            return;
        }
        let mut laps = timing::Laps::begin();
        let name = {
            let spec = &self.surfaces[index].spec;
            let tag = if output.connector.is_empty() {
                format!("{}", output.id.0)
            } else {
                output.connector.clone()
            };
            format!("{} {tag}", spec.name)
        };
        let node = match self.stage.create_buffer(&name) {
            Ok(node) => node,
            Err(error) => {
                self.log(
                    Level::Warn,
                    &format!("shell: {name} could not be made: {error}"),
                );
                return;
            }
        };
        let frame = if clip.is_some() {
            match self.stage.create_group(&format!("{name} frame")) {
                Ok(frame) => Some(frame),
                Err(error) => {
                    self.log(
                        Level::Warn,
                        &format!("shell: {name} could not be made: {error}"),
                    );
                    let _ = self.stage.destroy(node);
                    return;
                }
            }
        } else {
            None
        };
        laps.lap("nodes");
        let (band, accepts, look) = {
            let spec = &self.surfaces[index].spec;
            (spec.band, spec.input, spec.look.clone())
        };
        let made = match frame {
            // The frame holds the band and clips; the node is in it, in the frame's own pixels.
            Some(frame) => self
                .stage
                .set(frame, "band", Val::from(band.name()))
                .and_then(|()| self.stage.set(frame, "clip", Val::Bool(true)))
                .and_then(|()| self.stage.set(frame, "input", Val::Bool(false)))
                .map(|()| self.place_node(frame, whole))
                .and_then(|()| self.stage.set(node, "input", Val::Bool(accepts)))
                .and_then(|()| look.apply(&mut self.stage, node, &self.caps))
                .map(|()| self.place_node(node, local))
                .and_then(|()| self.stage.insert_into(node, frame))
                .and_then(|()| self.stage.insert_top(frame)),
            None => self
                .stage
                .set(node, "band", Val::from(band.name()))
                .and_then(|()| self.stage.set(node, "input", Val::Bool(accepts)))
                .and_then(|()| look.apply(&mut self.stage, node, &self.caps))
                .map(|()| self.place_node(node, local))
                .and_then(|()| self.stage.insert_top(node)),
        };
        if let Err(error) = made {
            self.log(
                Level::Warn,
                &format!("shell: {name} could not be set up: {error}"),
            );
            let _ = self.stage.destroy(node);
            if let Some(frame) = frame {
                let _ = self.stage.destroy(frame);
            }
            return;
        }
        laps.lap("setup");
        let attach = Attach {
            node,
            stack: node,
            output: output.clone(),
            origin: (rect.x, rect.y),
            tile: Rect::new(
                rect.x - output.x,
                rect.y - output.y,
                rect.width,
                rect.height,
            ),
            handle: self.handle.clone(),
        };
        let mut content = (self.surfaces[index].factory)(&attach);
        content.attached(&attach);
        content.set_waker(self.waker());
        laps.lap("factory");
        let scale = self.scale_of(node, output.scale);
        let mut pane = Pane {
            content,
            requested: scale,
            scale,
            frame: Frame::new(1, 1),
            owed: Owed::Whole,
            label: String::new(),
            draws: self.surfaces[index].spec.draws,
            logical: (rect.width, rect.height),
            rested: false,
        };
        configure(&mut pane, (rect.width, rect.height), scale, &self.caps);
        self.panes.insert(node, pane);
        laps.lap("configure");
        self.surfaces[index].slots.insert(
            output.id,
            Slot {
                node,
                layer: None,
                frame: frame.map(|frame| (frame, whole)),
                tiles: Vec::new(),
                rect,
                output_scale: output.scale,
                output: output.clone(),
            },
        );
        if !self.surfaces[index].visible {
            let target = frame.unwrap_or(node);
            let _ = self.stage.set(target, "visible", Val::Bool(false));
        }
        laps.lap("rest");
        if let Some(line) = laps.line(&format!("shell-laps slot {name}"), timing::LAPS_FLOOR) {
            self.log(Level::Info, &line);
        }
    }

    /// The scale a node's picture is made for: the larger of what the compositor published for the node (`buffer_scale`) and
    /// the scale the output composes at (`effective_scale`), which are the same number once the node is placed.
    fn scale_of(&mut self, node: Nid, output_scale: f64) -> f64 {
        let published = self.stage.get_num(node, "buffer_scale").unwrap_or(1.0);
        published.max(output_scale).max(1.0)
    }

    fn place_node(&mut self, node: Nid, rect: Rect) {
        for (property, value) in [
            ("x", rect.x),
            ("y", rect.y),
            ("width", rect.width),
            ("height", rect.height),
        ] {
            if let Err(error) = self.stage.set(node, property, Val::Num(value)) {
                self.log(
                    Level::Warn,
                    &format!("shell: {property} could not be written: {error}"),
                );
            }
        }
    }

    fn drop_pane(&mut self, node: Nid) {
        if self.focus.pointer.is_some_and(|(_, held)| held == node) {
            self.release_pointer();
        }
        self.panes.remove(&node);
        self.input.forget_node(node);
        if self.hover == Some(node) {
            self.hover = None;
            self.cursor = None;
            let _ = self.stage.set_cursor("");
        }
        let _ = self.stage.destroy(node);
    }

    /// Takes a surface's nodes off an output: every pane of it, and its frame with everything beneath.
    fn drop_slot(&mut self, slot: Slot) {
        if let Some((frame, _)) = slot.frame {
            self.drop_pane(slot.node);
            let _ = self.stage.destroy(frame);
            return;
        }
        if slot.tiles.is_empty() {
            self.drop_pane(slot.node);
            return;
        }
        for tile in &slot.tiles {
            self.panes.remove(&tile.node);
            self.input.forget_node(tile.node);
            if self.hover == Some(tile.node) {
                self.hover = None;
                self.cursor = None;
                let _ = self.stage.set_cursor("");
            }
        }
        let _ = self.stage.destroy(slot.node);
    }

    /// Makes, moves or remakes the nodes of a cover surface on `output`: a frame at the output's rectangle that clips, a layer in
    /// it, and in that the tiles of the picture (one, unless the picture passes the tree's limits). `rect` is the output's.
    fn ensure_cover(&mut self, index: usize, output: &OutputInfo, rect: Rect) {
        let local = Rect::new(0.0, 0.0, rect.width, rect.height);
        let grid = place::tiles(rect.width, rect.height, output.scale);
        if let Some(slot) = self.surfaces[index].slots.get(&output.id) {
            let same = slot.tiles.len() == grid.len()
                && slot
                    .tiles
                    .iter()
                    .zip(&grid)
                    .all(|(tile, rect)| tile.rect == *rect);
            if same {
                let (frame, layer, moved) = (slot.node, slot.layer, slot.rect != rect);
                let changed = slot.output != *output;
                let nodes: Vec<Nid> = slot.tiles.iter().map(|tile| tile.node).collect();
                if moved {
                    self.place_node(frame, rect);
                    if let Some(layer) = layer {
                        self.place_node(layer, local);
                    }
                }
                for node in nodes {
                    let scale = self.scale_of(node, output.scale);
                    let Some(pane) = self.panes.get_mut(&node) else {
                        continue;
                    };
                    let (width, height) = pane.logical;
                    if (pane.requested - scale).abs() > 1e-9 {
                        configure(pane, (width, height), scale, &self.caps);
                    }
                    if changed {
                        pane.content.output_changed(output);
                        pane.ask();
                    }
                }
                if let Some(slot) = self.surfaces[index].slots.get_mut(&output.id) {
                    slot.rect = rect;
                    slot.output_scale = output.scale;
                    slot.output.clone_from(output);
                }
                return;
            }
            // The tiles changed (the output was resized or rescaled across a limit): make them again.
            if let Some(slot) = self.surfaces[index].slots.remove(&output.id) {
                self.drop_slot(slot);
            }
        }
        let tag = if output.connector.is_empty() {
            format!("{}", output.id.0)
        } else {
            output.connector.clone()
        };
        // The compositor hands a node made under the name of one just destroyed the destroyed one's id, so a node made again is
        // named for the time it is.
        let made = {
            let key = (self.surfaces[index].id, output.id);
            let count = self.incarnations.entry(key).or_insert(0);
            *count += 1;
            *count
        };
        let name = if made == 1 {
            format!("{} {tag}", self.surfaces[index].spec.name)
        } else {
            format!("{} {tag} ({made})", self.surfaces[index].spec.name)
        };
        let (band, accepts, draws) = {
            let spec = &self.surfaces[index].spec;
            (spec.band, spec.input, spec.draws)
        };
        let (frame, layer) = match (
            self.stage.create_group(&format!("{name} frame")),
            self.stage.create_group(&format!("{name} layer")),
        ) {
            (Ok(frame), Ok(layer)) => (frame, layer),
            (frame, layer) => {
                for node in [frame, layer].into_iter().flatten() {
                    let _ = self.stage.destroy(node);
                }
                self.log(Level::Warn, &format!("shell: {name} could not be made"));
                return;
            }
        };
        let made = self
            .stage
            .set(frame, "band", Val::from(band.name()))
            .and_then(|()| self.stage.set(frame, "clip", Val::Bool(true)))
            // The groups are not what takes a press: the tiles are, so a click reaches them and what is under them.
            .and_then(|()| self.stage.set(frame, "input", Val::Bool(false)))
            .and_then(|()| self.stage.set(layer, "input", Val::Bool(false)))
            .map(|()| self.place_node(frame, rect))
            .map(|()| self.place_node(layer, local))
            .and_then(|()| self.stage.insert_into(layer, frame))
            .and_then(|()| self.stage.insert_top(frame));
        if let Err(error) = made {
            self.log(
                Level::Warn,
                &format!("shell: {name} could not be set up: {error}"),
            );
            let _ = self.stage.destroy(frame);
            return;
        }
        let mut tiles = Vec::with_capacity(grid.len());
        for (number, piece) in grid.iter().enumerate() {
            let tile_name = format!("{name} tile {number}");
            let node = match self.stage.create_buffer(&tile_name) {
                Ok(node) => node,
                Err(error) => {
                    self.log(
                        Level::Warn,
                        &format!("shell: {tile_name} could not be made: {error}"),
                    );
                    continue;
                }
            };
            let made = self
                .stage
                .set(node, "input", Val::Bool(accepts))
                .map(|()| self.place_node(node, *piece))
                .and_then(|()| self.stage.insert_into(node, layer));
            if let Err(error) = made {
                self.log(
                    Level::Warn,
                    &format!("shell: {tile_name} could not be set up: {error}"),
                );
                let _ = self.stage.destroy(node);
                continue;
            }
            let attach = Attach {
                node: layer,
                stack: frame,
                output: output.clone(),
                origin: (rect.x + piece.x, rect.y + piece.y),
                tile: *piece,
                handle: self.handle.clone(),
            };
            let mut content = (self.surfaces[index].factory)(&attach);
            content.attached(&attach);
            content.set_waker(self.waker());
            let scale = self.scale_of(node, output.scale);
            let mut pane = Pane {
                content,
                requested: scale,
                scale,
                frame: Frame::new(1, 1),
                logical: (piece.width, piece.height),
                owed: Owed::Whole,
                label: String::new(),
                draws,
                rested: false,
            };
            configure(&mut pane, (piece.width, piece.height), scale, &self.caps);
            self.panes.insert(node, pane);
            tiles.push(Tile { node, rect: *piece });
        }
        self.surfaces[index].slots.insert(
            output.id,
            Slot {
                node: frame,
                layer: Some(layer),
                frame: None,
                tiles,
                rect,
                output_scale: output.scale,
                output: output.clone(),
            },
        );
    }

    /// Sums what the surfaces reserve per output and writes it where it changed.
    fn reserve(&mut self, live: &[OutputInfo]) {
        let mut want: BTreeMap<Nid, [u32; 4]> = BTreeMap::new();
        for surface in &self.surfaces {
            let Some(edge) = surface.spec.exclusive else {
                continue;
            };
            for (output, slot) in &surface.slots {
                let zone = surface.zone.unwrap_or_else(|| {
                    place::exclusive_zone(edge, surface.spec.anchor, slot.rect, surface.spec.margin)
                });
                let insets = want.entry(*output).or_insert([0; 4]);
                let at = match edge {
                    Edge::Top => 0,
                    Edge::Right => 1,
                    Edge::Bottom => 2,
                    Edge::Left => 3,
                };
                insets[at] += zone;
            }
        }
        // An output that lost every reserving surface is written once with zeros, so its room is given back.
        for output in self.reserved.keys().copied().collect::<Vec<_>>() {
            if live.iter().any(|o| o.id == output) {
                want.entry(output).or_insert([0; 4]);
            } else {
                self.reserved.remove(&output);
            }
        }
        for (output, insets) in want {
            if self.reserved.get(&output) == Some(&insets) {
                continue;
            }
            match self.stage.reserve(output, insets) {
                Ok(()) => {
                    self.reserved.insert(output, insets);
                }
                Err(error) => self.log(
                    Level::Warn,
                    &format!("shell: room could not be reserved: {error}"),
                ),
            }
        }
    }

    // ---- requests ---------------------------------------------------------------------------------------------------

    /// Serves what contents asked for about the size and place of a card that is open, and leaves every other request queued, in its
    /// order and ahead of what is queued from here on. Returns whether anything was asked, served or not.
    fn serve_geometry(&mut self) -> bool {
        let requests = std::mem::take(&mut self.handle.queue.borrow_mut().requests);
        let open = |id: PopupId| {
            self.popups
                .iter()
                .any(|popup| popup.id == id && popup.is_open())
        };
        let (now, later): (Vec<Request>, Vec<Request>) =
            requests.into_iter().partition(|request| match request {
                Request::ResizePopup { id, .. } => open(*id),
                Request::PopupNumber { id, property, .. } => {
                    matches!(*property, "x" | "y" | "width" | "height") && open(*id)
                }
                _ => false,
            });
        let any = !now.is_empty() || !later.is_empty();
        for request in now {
            match request {
                Request::ResizePopup { id, size } => self.resize_popup(id, size),
                Request::PopupNumber {
                    id,
                    property,
                    value,
                } => self.popup_number(id, property, value),
                _ => {}
            }
        }
        let mut queue = self.handle.queue.borrow_mut();
        let added = std::mem::replace(&mut queue.requests, later);
        queue.requests.extend(added);
        any
    }

    /// Serves what contents asked for. Returns whether there was anything.
    fn serve_requests(&mut self, now: Instant) -> bool {
        let requests = std::mem::take(&mut self.handle.queue.borrow_mut().requests);
        let any = !requests.is_empty();
        for request in requests {
            let (kind, began) = (request.kind(), Instant::now());
            self.serve_request(request, now);
            self.timing.request(kind, began);
        }
        any
    }

    fn serve_request(&mut self, request: Request, now: Instant) {
        match request {
            Request::OpenPopup { id, spec, content } => self.open_popup(id, spec, content),
            Request::ClosePopup(id) => self.close_popup(id, now),
            Request::CloseAllPopups => self.close_all_popups(now),
            Request::Mount { id, spec, content } => self.mount(id, *spec, content),
            Request::ResizeMount { id, size } => self.resize_mount(id, size),
            Request::Unmount(id) => {
                if let Some(node) = self.mounts.remove(&id) {
                    self.drop_pane(node);
                }
            }
            Request::OpenPopupWith { id, build } => {
                let began = Instant::now();
                let began_us = timing::mono_us();
                let built = build();
                self.timing.request("popup build", began);
                if self.timing.every() {
                    self.stage.log(
                        Level::Info,
                        &format!(
                            "shell-popup-build turn={} id={} began_us={began_us} ended_us={} made={}",
                            self.turn,
                            id.0,
                            timing::mono_us(),
                            built.is_some()
                        ),
                    );
                }
                if let Some((spec, content)) = built {
                    self.open_popup(id, Box::new(spec), content);
                } else {
                    self.handle.queue.borrow_mut().asked.remove(&id.0);
                }
            }
            Request::ResizePopup { id, size } => self.resize_popup(id, size),
            Request::PopupViews { id, views } => self.apply_views(id, &views),
            Request::Animate { node, motion } => {
                self.animate(node, &motion);
            }
            Request::SetLook { node, look } => {
                if let Err(error) = look.apply(&mut self.stage, node, &self.caps) {
                    self.log(
                        Level::Warn,
                        &format!("shell: a look could not be applied: {error}"),
                    );
                }
            }
            Request::SetZone { surface, zone } => {
                if let Some(state) = self.surfaces.iter_mut().find(|s| s.id == surface) {
                    state.zone = zone;
                }
                let live: Vec<OutputInfo> =
                    self.outputs.iter().filter(|o| o.enabled).cloned().collect();
                self.reserve(&live);
            }
            Request::SetSurface {
                surface,
                size,
                margin,
            } => self.set_surface(surface, size, margin),
            Request::SurfaceOffset { surface, offset } => self.set_offset(surface, offset),
            Request::SurfaceAnchor { surface, anchor } => {
                self.set_placement(surface, Some(anchor), None);
            }
            Request::SurfaceClip { surface, clip } => {
                self.set_placement(surface, None, Some(clip));
            }
            Request::SurfaceVisible { surface, visible } => self.set_visible(surface, visible),
            Request::OutputInsets { connector } => {
                let live: Vec<OutputInfo> = self
                    .outputs
                    .iter()
                    .filter(|o| {
                        o.connector == connector && o.enabled && o.width > 0.0 && o.height > 0.0
                    })
                    .cloned()
                    .collect();
                for output in &live {
                    for index in 0..self.surfaces.len() {
                        if self.surfaces[index].spec.inset
                            && self.surfaces[index].slots.contains_key(&output.id)
                        {
                            self.ensure_slot(index, output);
                        }
                    }
                }
            }
            Request::SurfaceExclusive { surface, edge } => {
                if let Some(state) = self.surfaces.iter_mut().find(|s| s.id == surface) {
                    state.spec.exclusive = edge;
                }
                let live: Vec<OutputInfo> = self
                    .outputs
                    .iter()
                    .filter(|o| o.enabled && o.width > 0.0 && o.height > 0.0)
                    .cloned()
                    .collect();
                self.reserve(&live);
            }
            Request::GrabPointer(node) => self.grab_pointer(node),
            Request::GrabPopupPointer(id) => {
                if let Some(node) = self
                    .popups
                    .iter()
                    .find(|popup| popup.id == id && popup.is_open())
                    .map(|popup| popup.node)
                {
                    self.grab_pointer(node);
                }
            }
            Request::ReleasePointer => self.release_pointer(),
            Request::Repaint(node) => {
                if let Some(pane) = self.panes.get_mut(&node) {
                    pane.ask();
                }
            }
            Request::PopupNumber {
                id,
                property,
                value,
            } => self.popup_number(id, property, value),
            Request::PopupClip { id, rect } => self.popup_clip(id, rect),
            Request::PopupVisible { id, visible } => self.popup_visible(id, visible),
            Request::FocusPopup(id) => {
                let node = self
                    .popups
                    .iter()
                    .find(|p| p.id == id && p.is_open())
                    .map(|p| p.node);
                if node.is_some() {
                    self.focus.preferred = node;
                    self.refocus();
                }
            }
            Request::PopupAnimate { id, mut motion } => {
                let Some(popup) = self.popups.iter_mut().find(|p| p.id == id && p.is_open()) else {
                    return;
                };
                let target = popup.node;
                let origin = popup.clip_origin.unwrap_or_else(|| {
                    self.outputs
                        .iter()
                        .find(|o| o.id == popup.output)
                        .map_or((0.0, 0.0), |o| (o.x, o.y))
                });
                match motion.property {
                    "x" => {
                        popup.rect.x = motion.to;
                        motion.to -= origin.0;
                    }
                    "y" => {
                        popup.rect.y = motion.to;
                        motion.to -= origin.1;
                    }
                    _ => {}
                }
                self.animate(target, &motion);
            }
            Request::Set { node, .. }
            | Request::SetScale { node, .. }
            | Request::Zoom { node, .. }
            | Request::Raise(node)
                if !self.is_ours(node) => {}
            Request::Set {
                node,
                property,
                value,
            } => {
                if let Err(error) = self.stage.set(node, property, Val::Num(value)) {
                    self.log(
                        Level::Warn,
                        &format!("shell: {property} could not be written: {error}"),
                    );
                }
            }
            Request::Zoom { node, zoom } => {
                self.zoom(node, &zoom);
            }
            Request::Raise(node) => {
                if let Err(error) = self.stage.insert_top(node) {
                    self.log(
                        Level::Warn,
                        &format!("shell: a node could not be raised: {error}"),
                    );
                }
            }
            Request::SetScale { node, scale } => {
                if let Err(error) =
                    self.stage
                        .set(node, "scale", Val::List(vec![scale, scale, 1.0]))
                {
                    self.log(
                        Level::Warn,
                        &format!("shell: a scale could not be written: {error}"),
                    );
                }
            }
        }
    }

    /// Changes a surface's size or margin and puts its nodes where that says.
    fn set_surface(&mut self, surface: SurfaceId, size: Option<Size>, margin: Option<Margin>) {
        let Some(index) = self.surfaces.iter().position(|s| s.id == surface) else {
            return;
        };
        {
            let spec = &mut self.surfaces[index].spec;
            if let Some(size) = size {
                spec.size = size;
            }
            if let Some(margin) = margin {
                spec.margin = margin;
            }
        }
        let live: Vec<OutputInfo> = self
            .outputs
            .iter()
            .filter(|o| o.enabled && o.width > 0.0 && o.height > 0.0)
            .cloned()
            .collect();
        let on: Vec<Nid> = self.surfaces[index].slots.keys().copied().collect();
        for output in live.iter().filter(|output| on.contains(&output.id)) {
            self.ensure_slot(index, output);
        }
        self.reserve(&live);
    }

    /// Anchors a surface to other edges, or moves the edge of its clip, and puts its nodes where that says.
    fn set_placement(&mut self, surface: SurfaceId, anchor: Option<Anchor>, clip: Option<Margin>) {
        let Some(index) = self.surfaces.iter().position(|s| s.id == surface) else {
            return;
        };
        if let Some(anchor) = anchor {
            self.surfaces[index].spec.anchor = anchor;
        }
        if let Some(clip) = clip
            && self.surfaces[index].spec.clip.is_some()
        {
            self.surfaces[index].spec.clip = Some(clip);
        }
        let live: Vec<OutputInfo> = self
            .outputs
            .iter()
            .filter(|o| o.enabled && o.width > 0.0 && o.height > 0.0)
            .cloned()
            .collect();
        let on: Vec<Nid> = self.surfaces[index].slots.keys().copied().collect();
        for output in live.iter().filter(|output| on.contains(&output.id)) {
            self.ensure_slot(index, output);
        }
        self.reserve(&live);
    }

    /// Shows or hides the nodes of a surface.
    fn set_visible(&mut self, surface: SurfaceId, visible: bool) {
        let Some(index) = self.surfaces.iter().position(|s| s.id == surface) else {
            return;
        };
        if self.surfaces[index].visible == visible {
            return;
        }
        self.surfaces[index].visible = visible;
        let nodes: Vec<Nid> = self.surfaces[index]
            .slots
            .values()
            .map(|slot| slot.frame.map_or(slot.node, |(frame, _)| frame))
            .collect();
        for node in nodes {
            if let Err(error) = self.stage.set(node, "visible", Val::Bool(visible)) {
                self.log(
                    Level::Warn,
                    &format!("shell: a surface could not be shown or hidden: {error}"),
                );
            }
        }
    }

    /// Moves the nodes of a surface to `offset` from where its anchor, size and margin put them, without making anything again.
    fn set_offset(&mut self, surface: SurfaceId, offset: (f64, f64)) {
        let Some(index) = self.surfaces.iter().position(|s| s.id == surface) else {
            return;
        };
        if self.surfaces[index].offset == offset {
            return;
        }
        self.surfaces[index].offset = offset;
        let writes: Vec<(Nid, Rect)> = self.surfaces[index]
            .slots
            .values()
            .filter(|slot| slot.tiles.is_empty())
            .map(|slot| {
                (
                    slot.node,
                    shifted(
                        slot.rect,
                        slot.frame.map(|(_, frame)| (frame.x, frame.y)),
                        offset,
                    ),
                )
            })
            .collect();
        for (node, rect) in writes {
            for (property, value) in [("x", rect.x), ("y", rect.y)] {
                if let Err(error) = self.stage.set(node, property, Val::Num(value)) {
                    self.log(
                        Level::Warn,
                        &format!("shell: {property} could not be written: {error}"),
                    );
                }
            }
        }
    }

    /// Takes the seat's pointer for `node`.
    fn grab_pointer(&mut self, node: Nid) {
        if self.focus.pointer.is_some_and(|(_, held)| held == node) {
            return;
        }
        self.release_pointer();
        if !self.panes.contains_key(&node) {
            return;
        }
        match self.stage.grab(node, GrabScope::Pointer) {
            Ok(grab) => self.focus.pointer = Some((grab, node)),
            Err(error) => self.log(
                Level::Warn,
                &format!("shell: the pointer could not be taken: {error}"),
            ),
        }
    }

    fn release_pointer(&mut self) {
        if let Some((grab, _)) = self.focus.pointer.take() {
            self.stage.release(grab);
        }
    }

    /// Whether `node` is one the shell has made and not taken away: a request that names another (a surface that was made again
    /// between the request and the turn that serves it) is dropped.
    fn is_ours(&self, node: Nid) -> bool {
        self.panes.contains_key(&node)
            || self.popups.iter().any(|popup| popup.node == node)
            || self.surfaces.iter().any(|surface| {
                surface
                    .slots
                    .values()
                    .any(|slot| slot.node == node || slot.layer == Some(node))
            })
    }

    /// Plays `motion` on `node`. `false` when the compositor refused the write: the property keeps the value it has.
    pub fn animate(&mut self, node: Nid, motion: &Motion) -> bool {
        // A size waiting for its picture writes the place with it: not the axis a motion plays on, which that write would end.
        if let Some(popup) = self.popups.iter_mut().find(|popup| popup.node == node) {
            match motion.property {
                "x" => popup.moving.0 = true,
                "y" => popup.moving.1 = true,
                _ => {}
            }
        }
        let timing = Timed {
            seconds: motion.seconds,
            delay: motion.delay,
            samples: motion.curve.sample_for(motion.seconds),
        };
        if let Err(error) = self
            .stage
            .set_timed(node, motion.property, motion.to, &timing)
        {
            self.log(
                Level::Warn,
                &format!("shell: {} could not be animated: {error}", motion.property),
            );
            return false;
        }
        true
    }

    /// Plays `zoom` on `node`: the scale is set to where it starts, then played to where it ends. `false` when a write was
    /// refused: the scale is then wherever the writes left it.
    pub fn zoom(&mut self, node: Nid, zoom: &Zoom) -> bool {
        let list = |scale: f64| vec![scale, scale, 1.0];
        if let Err(error) = self.stage.set(node, "scale", Val::List(list(zoom.from))) {
            self.log(
                Level::Warn,
                &format!("shell: a scale could not be written: {error}"),
            );
            return false;
        }
        let timing = Timed {
            seconds: zoom.seconds,
            delay: zoom.delay,
            samples: zoom.curve.sample_for(zoom.seconds),
        };
        if let Err(error) = self
            .stage
            .set_timed_list(node, "scale", &list(zoom.to), &timing)
        {
            self.log(
                Level::Warn,
                &format!("shell: a scale could not be animated: {error}"),
            );
            return false;
        }
        true
    }

    // ---- mounted contents -------------------------------------------------------------------------------------------

    /// Makes the node of a mounted content under its parent and paints the content into it.
    fn mount(&mut self, id: MountId, spec: MountSpec, mut content: Box<dyn Content>) {
        let name = format!("{}#{}", spec.name, id.0);
        let node = match self.stage.create_buffer(&name) {
            Ok(node) => node,
            Err(error) => {
                self.log(
                    Level::Warn,
                    &format!("shell: {name} could not be made: {error}"),
                );
                return;
            }
        };
        let mut made = Ok(());
        for (property, value) in spec.set {
            made = made.and_then(|()| self.stage.set(node, property, value));
        }
        let made = made
            .and_then(|()| self.stage.set(node, "width", Val::Num(spec.size.0)))
            .and_then(|()| self.stage.set(node, "height", Val::Num(spec.size.1)))
            .and_then(|()| self.stage.insert_into(node, spec.parent));
        if let Err(error) = made {
            self.log(
                Level::Warn,
                &format!("shell: {name} could not be set up: {error}"),
            );
            let _ = self.stage.destroy(node);
            return;
        }
        content.set_waker(self.waker());
        let scale = self.scale_of(node, 1.0);
        let mut pane = Pane {
            content,
            requested: scale,
            scale,
            frame: Frame::new(1, 1),
            owed: Owed::Whole,
            label: String::new(),
            draws: true,
            logical: spec.size,
            rested: false,
        };
        configure(&mut pane, spec.size, scale, &self.caps);
        self.panes.insert(node, pane);
        self.mounts.insert(id, node);
        if let Some(on_node) = spec.on_node {
            on_node(node);
        }
    }

    /// Gives a mounted content's node and picture a new size.
    fn resize_mount(&mut self, id: MountId, size: (f64, f64)) {
        let Some(&node) = self.mounts.get(&id) else {
            return;
        };
        let Some(pane) = self.panes.get_mut(&node) else {
            return;
        };
        if pane.logical == size {
            return;
        }
        let scale = pane.requested;
        configure(pane, size, scale, &self.caps);
        for (property, value) in [("width", size.0), ("height", size.1)] {
            if let Err(error) = self.stage.set(node, property, Val::Num(value)) {
                self.log(
                    Level::Warn,
                    &format!("shell: a mounted node could not be resized: {error}"),
                );
            }
        }
    }

    // ---- popups -----------------------------------------------------------------------------------------------------

    fn open_popup(&mut self, id: PopupId, spec: Box<PopupSpec>, content: Box<dyn Content>) {
        let mut laps = timing::Laps::begin();
        self.pressed_outside.clear();
        let live: Vec<&OutputInfo> = self
            .outputs
            .iter()
            .filter(|o| o.enabled && o.width > 0.0)
            .collect();
        let centre = (
            spec.anchor.x + spec.anchor.width / 2.0,
            spec.anchor.y + spec.anchor.height / 2.0,
        );
        let Some(output) = live
            .iter()
            .find(|o| Rect::new(o.x, o.y, o.width, o.height).contains(centre.0, centre.1))
            .or_else(|| live.iter().find(|o| o.primary))
            .or(live.first())
            .map(|o| (*o).clone())
        else {
            self.log(
                Level::Warn,
                &format!("shell: popup {} has no output to open on", spec.name),
            );
            return;
        };
        let bounds = Rect::new(output.x, output.y, output.width, output.height);
        let rect = spec.rect.unwrap_or_else(|| {
            place::place_popup(
                spec.anchor,
                spec.size,
                spec.side,
                spec.align,
                spec.gap,
                bounds,
            )
        });
        if let Some(at) = self.revivable(&spec, output.id, rect) {
            self.revive_popup(at, id, spec, content, &output, rect);
            return;
        }
        let layer = if spec.free {
            self.ensure_cards(&output)
        } else {
            self.ensure_layer(&output)
        };
        let Some(layer) = layer else {
            return;
        };
        laps.lap("layer");
        let name = format!("{}#{}", spec.name, id.0);
        let node = match self.stage.create_buffer(&name) {
            Ok(node) => node,
            Err(error) => {
                self.log(
                    Level::Warn,
                    &format!("shell: {name} could not be made: {error}"),
                );
                return;
            }
        };
        // A card with a clip sits in a clipping group of its own, and its place is the group's.
        let wrapper = spec.clip.filter(|_| spec.free).and_then(|clip| {
            self.make_clip(&name, clip, bounds, layer)
                .map(|group| (group, clip))
        });
        let container = wrapper.map_or(layer, |(group, _)| group);
        let clip_origin = wrapper.map(|(_, clip)| (clip.x, clip.y));
        let origin = clip_origin.unwrap_or((bounds.x, bounds.y));
        let (local_x, local_y) = (rect.x - origin.0, rect.y - origin.1);
        let motion = spec.motion.filter(|motion| motion.seconds > 0.0);
        let entrance = spec
            .entrance
            .filter(|entrance| entrance.seconds > 0.0 && spec.free);
        // With a motion the popup starts invisible and `slide` pixels from its place, toward the side it opened from.
        let rises = rect.y < spec.anchor.y;
        let (start_y, hidden) = match motion {
            Some(motion) if !rises => (local_y - motion.slide, true),
            Some(motion) => (local_y + motion.slide, true),
            None => (local_y, false),
        };
        let zoom = motion.and(spec.zoom_from);
        let (pivot_x, pivot_y) = spec
            .zoom_origin
            .unwrap_or_else(|| popup_pivot(spec.side, rises));
        let made = self
            .stage
            .set(
                node,
                "x",
                Val::Num(local_x + entrance.map_or(0.0, |e| e.slide_x)),
            )
            .and_then(|()| self.stage.set(node, "y", Val::Num(start_y)))
            .and_then(|()| self.stage.set(node, "width", Val::Num(rect.width)))
            .and_then(|()| self.stage.set(node, "height", Val::Num(rect.height)))
            .and_then(|()| self.stage.set(node, "pivot_x", Val::Num(pivot_x)))
            .and_then(|()| self.stage.set(node, "pivot_y", Val::Num(pivot_y)))
            .and_then(|()| {
                if hidden {
                    self.stage.set(node, "opacity", Val::Num(0.0))
                } else if let Some(entrance) = entrance {
                    self.stage
                        .set(node, "opacity", Val::Num(entrance.from_opacity))
                } else {
                    Ok(())
                }
            })
            .and_then(|()| {
                if spec.input {
                    Ok(())
                } else {
                    self.stage.set(node, "input", Val::Bool(false))
                }
            })
            .and_then(|()| spec.look.apply(&mut self.stage, node, &self.caps))
            .and_then(|()| self.stage.insert_into(node, container));
        if let Err(error) = made {
            self.log(
                Level::Warn,
                &format!("shell: {name} could not be set up: {error}"),
            );
            let _ = self.stage.destroy(node);
            if let Some((group, _)) = wrapper {
                let _ = self.stage.destroy(group);
            }
            self.drop_layer_if_unused(output.id);
            return;
        }
        laps.lap("nodes");
        let scale = self.scale_of(node, output.scale);
        let mut content = content;
        content.attached(&Attach {
            node,
            stack: node,
            output: output.clone(),
            origin: (rect.x, rect.y),
            tile: Rect::new(
                rect.x - output.x,
                rect.y - output.y,
                rect.width,
                rect.height,
            ),
            handle: self.handle.clone(),
        });
        content.set_waker(self.waker());
        laps.lap("attach");
        let mut pane = Pane {
            content,
            requested: scale,
            scale,
            frame: Frame::new(1, 1),
            owed: Owed::Whole,
            label: String::new(),
            draws: true,
            logical: (rect.width, rect.height),
            rested: false,
        };
        configure(&mut pane, (rect.width, rect.height), scale, &self.caps);
        self.panes.insert(node, pane);
        laps.lap("configure");
        let opening = motion
            .map(|motion| Opening {
                motion,
                zoom,
                y: (motion.slide != 0.0).then_some(local_y),
                entrance: entrance.map(|entrance| (entrance, local_x)),
            })
            .or_else(|| {
                entrance.map(|entrance| Opening {
                    motion: PopupMotion {
                        seconds: entrance.seconds,
                        curve: entrance.curve,
                        slide: 0.0,
                        close: None,
                    },
                    zoom: None,
                    y: None,
                    entrance: Some((entrance, local_x)),
                })
            });
        let spec_views = spec.views.clone();
        self.popups.push(PopupState {
            id,
            node,
            output: output.id,
            spec,
            rect,
            clip_origin,
            wrapper: wrapper.map(|(group, _)| group),
            phase: Phase::Open,
            opening,
            views: Vec::new(),
            size_pending: false,
            place_pending: false,
            moving: (false, false),
        });
        let asked_us = self.handle.queue.borrow_mut().asked.remove(&id.0);
        if self.timing.every() {
            let seen = self
                .popups
                .last()
                .map(|popup| (popup.spec.name.clone(), popup.rect));
            let (name, rect) = seen.unwrap_or_default();
            self.stage.log(
                Level::Info,
                &format!(
                    "shell-popup node={} name={} size={}x{} id={} turn={} mono_us={} asked_us={}",
                    node.0,
                    name.replace(' ', "_"),
                    rect.width,
                    rect.height,
                    id.0,
                    self.turn,
                    timing::mono_us(),
                    asked_us.unwrap_or(0)
                ),
            );
        }
        self.sync_catcher(output.id);
        laps.lap("catcher");
        self.apply_views(id, &spec_views);
        laps.lap("views");
        self.refocus();
        laps.lap("focus");
        if let Some(on_open) = self
            .popups
            .last()
            .and_then(|p| p.spec.hooks.on_open.clone())
        {
            on_open();
        }
        laps.lap("on_open");
        if let Some(line) = laps.line("shell-laps popup", timing::LAPS_FLOOR) {
            self.log(Level::Info, &line);
        }
    }

    /// The popup, fading out, that a popup opened as `spec` at `rect` on `output` takes over: the same card asked for again before it
    /// has gone (a control pressed again while the card closes). `ShellPopup.qml` keeps its card when it is shown again, and runs
    /// the reveal from the opacity and scale the card has (`:121-129`), so a card opened again mid-fade neither starts over from
    /// nothing nor leaves the old one fading beside the new one.
    fn revivable(&self, spec: &PopupSpec, output: Nid, rect: Rect) -> Option<usize> {
        const NEAR: f64 = 0.5;
        if spec.free || spec.motion.is_none_or(|m| m.seconds <= 0.0) {
            return None;
        }
        self.popups.iter().position(|popup| {
            popup.phase == Phase::Closing
                && popup.output == output
                && popup.wrapper.is_none()
                && !popup.spec.free
                && popup.spec.parent == spec.parent
                && popup.spec.name == spec.name
                && popup.spec.motion.is_some()
                && (popup.rect.x - rect.x).abs() < NEAR
                && (popup.rect.width - rect.width).abs() < NEAR
                // A card that hangs from the top edge of its place keeps its top; one over its anchor keeps its bottom.
                && ((popup.rect.y - rect.y).abs() < NEAR
                    || (popup.rect.y + popup.rect.height - rect.y - rect.height).abs() < NEAR)
        })
    }

    /// Opens the popup `id` on the node of the closing popup at `at`: the node keeps the opacity, scale and place the compositor has
    /// it at, and plays on to its end from there, along the whole motion. The content, the spec and the id are the new popup's.
    fn revive_popup(
        &mut self,
        at: usize,
        id: PopupId,
        spec: Box<PopupSpec>,
        content: Box<dyn Content>,
        output: &OutputInfo,
        rect: Rect,
    ) {
        let (node, old_rect, old_id, old_close) = {
            let popup = &self.popups[at];
            (
                popup.node,
                popup.rect,
                popup.id,
                popup.spec.hooks.on_close.clone(),
            )
        };
        self.deadlines
            .retain(|(_, Deadline::Remove(other))| *other != old_id);
        let origin = (output.x, output.y);
        let (local_x, local_y) = (rect.x - origin.0, rect.y - origin.1);
        let rises = rect.y < spec.anchor.y;
        let (pivot_x, pivot_y) = spec
            .zoom_origin
            .unwrap_or_else(|| popup_pivot(spec.side, rises));
        let mut made = Ok(());
        for (property, value, wanted) in [
            ("x", local_x, (old_rect.x - rect.x).abs() > f64::EPSILON),
            ("y", local_y, (old_rect.y - rect.y).abs() > f64::EPSILON),
            ("width", rect.width, old_rect.width != rect.width),
            ("height", rect.height, old_rect.height != rect.height),
            ("pivot_x", pivot_x, true),
            ("pivot_y", pivot_y, true),
        ] {
            if wanted {
                made = made.and_then(|()| self.stage.set(node, property, Val::Num(value)));
            }
        }
        let made = made
            .and_then(|()| self.stage.set(node, "input", Val::Bool(spec.input)))
            .and_then(|()| spec.look.apply(&mut self.stage, node, &self.caps));
        if let Err(error) = made {
            self.log(
                Level::Warn,
                &format!("shell: {} could not be opened again: {error}", spec.name),
            );
        }
        let scale = self.scale_of(node, output.scale);
        let mut content = content;
        content.attached(&Attach {
            node,
            stack: node,
            output: output.clone(),
            origin: (rect.x, rect.y),
            tile: Rect::new(
                rect.x - output.x,
                rect.y - output.y,
                rect.width,
                rect.height,
            ),
            handle: self.handle.clone(),
        });
        content.set_waker(self.waker());
        let mut pane = Pane {
            content,
            requested: scale,
            scale,
            frame: Frame::new(1, 1),
            owed: Owed::Whole,
            label: String::new(),
            draws: true,
            logical: (rect.width, rect.height),
            rested: false,
        };
        configure(&mut pane, (rect.width, rect.height), scale, &self.caps);
        self.panes.insert(node, pane);
        let motion = spec.motion.filter(|motion| motion.seconds > 0.0);
        let views = spec.views.clone();
        let on_open = spec.hooks.on_open.clone();
        let output_id = output.id;
        {
            let popup = &mut self.popups[at];
            popup.id = id;
            popup.spec = spec;
            popup.rect = rect;
            popup.phase = Phase::Open;
            popup.opening = None;
            popup.size_pending = false;
            popup.place_pending = false;
        }
        if let Some(motion) = motion {
            // From what is on screen: a timed write starts at the node's current value, so neither the fade nor the scale
            // is written first.
            self.animate(
                node,
                &Motion {
                    property: "opacity",
                    to: 1.0,
                    seconds: motion.seconds,
                    delay: 0.0,
                    curve: motion.curve,
                },
            );
            if self.popups[at].spec.zoom_from.is_some() {
                let timing = Timed {
                    seconds: motion.seconds,
                    delay: 0.0,
                    samples: motion.curve.sample_for(motion.seconds),
                };
                if let Err(error) =
                    self.stage
                        .set_timed_list(node, "scale", &[1.0, 1.0, 1.0], &timing)
                {
                    self.log(
                        Level::Warn,
                        &format!("shell: a scale could not be animated: {error}"),
                    );
                }
            }
        }
        self.sync_catcher(output_id);
        self.apply_views(id, &views);
        self.refocus();
        if let Some(on_open) = on_open {
            on_open();
        }
        if let Some(on_close) = old_close {
            on_close();
        }
    }

    /// Shows or hides a popup: the card's node and the live window views over it.
    fn popup_visible(&mut self, id: PopupId, visible: bool) {
        let Some(popup) = self.popups.iter().find(|p| p.id == id && p.is_open()) else {
            return;
        };
        let nodes: Vec<Nid> = std::iter::once(popup.node)
            .chain(popup.views.iter().copied())
            .collect();
        for node in nodes {
            if let Err(error) = self.stage.set(node, "visible", Val::Bool(visible)) {
                self.log(
                    Level::Warn,
                    &format!("shell: a popup could not be shown or hidden: {error}"),
                );
            }
        }
    }

    /// Writes a number to a popup, translating a global `x` or `y` to the output's own: a card's place is its own.
    fn popup_number(&mut self, id: PopupId, property: &'static str, value: f64) {
        let Some(popup) = self.popups.iter_mut().find(|p| p.id == id && p.is_open()) else {
            return;
        };
        let node = popup.node;
        let origin = popup.clip_origin.unwrap_or_else(|| {
            self.outputs
                .iter()
                .find(|o| o.id == popup.output)
                .map_or((0.0, 0.0), |o| (o.x, o.y))
        });
        let value = match property {
            "x" => {
                popup.rect.x = value;
                popup.moving.0 = false;
                value - origin.0
            }
            "y" => {
                popup.rect.y = value;
                popup.moving.1 = false;
                value - origin.1
            }
            _ => value,
        };
        // A card whose new size waits for its picture moves with it: placed first, its old picture would sit at the new place.
        if popup.size_pending && matches!(property, "x" | "y") {
            popup.place_pending = true;
            return;
        }
        if let Err(error) = self.stage.set(node, property, Val::Num(value)) {
            self.log(
                Level::Warn,
                &format!("shell: {property} of a popup could not be written: {error}"),
            );
        }
    }

    /// A clipping group for the free card `name` at `clip` (global pixels), in `layer` on the output at `bounds`.
    fn make_clip(&mut self, name: &str, clip: Rect, bounds: Rect, layer: Nid) -> Option<Nid> {
        let group = match self.stage.create_group(&format!("{name} clip")) {
            Ok(group) => group,
            Err(error) => {
                self.log(
                    Level::Warn,
                    &format!("shell: the clip of {name} could not be made: {error}"),
                );
                return None;
            }
        };
        let local = Rect::new(
            clip.x - bounds.x,
            clip.y - bounds.y,
            clip.width,
            clip.height,
        );
        let made = self
            .stage
            .set(group, "clip", Val::Bool(true))
            // A group takes input by default, and the topmost node under the point takes it: one card's group would hold the
            // presses of every card below it. The card is what takes a press.
            .and_then(|()| self.stage.set(group, "input", Val::Bool(false)))
            .map(|()| self.place_node(group, local))
            .and_then(|()| self.stage.insert_into(group, layer));
        if let Err(error) = made {
            self.log(
                Level::Warn,
                &format!("shell: the clip of {name} could not be set up: {error}"),
            );
            let _ = self.stage.destroy(group);
            return None;
        }
        Some(group)
    }

    /// Moves and resizes the clip of a free card.
    fn popup_clip(&mut self, id: PopupId, clip: Rect) {
        let Some(popup) = self.popups.iter_mut().find(|p| p.id == id && p.is_open()) else {
            return;
        };
        let (Some(group), Some(old)) = (popup.wrapper, popup.clip_origin) else {
            return;
        };
        let (node, rect) = (popup.node, popup.rect);
        popup.clip_origin = Some((clip.x, clip.y));
        let bounds = self
            .outputs
            .iter()
            .find(|o| o.id == popup.output)
            .map_or((0.0, 0.0), |o| (o.x, o.y));
        self.place_node(
            group,
            Rect::new(
                clip.x - bounds.0,
                clip.y - bounds.1,
                clip.width,
                clip.height,
            ),
        );
        if old != (clip.x, clip.y) {
            let _ = self.stage.set(node, "x", Val::Num(rect.x - clip.x));
            let _ = self.stage.set(node, "y", Val::Num(rect.y - clip.y));
        }
    }

    /// The group the free cards of `output` go in, made if there is none: no catcher, so a click beside a card goes through.
    fn ensure_cards(&mut self, output: &OutputInfo) -> Option<Nid> {
        if let Some(cards) = self.cards.get(&output.id) {
            return Some(cards.group);
        }
        let rect = Rect::new(output.x, output.y, output.width, output.height);
        let tag = if output.connector.is_empty() {
            format!("{}", output.id.0)
        } else {
            output.connector.clone()
        };
        let group = match self.stage.create_group(&format!("bingux-cards {tag}")) {
            Ok(node) => node,
            Err(error) => {
                self.log(
                    Level::Warn,
                    &format!("shell: the card layer could not be made: {error}"),
                );
                return None;
            }
        };
        let made = self
            .stage
            .set(group, "band", Val::from(Band::Overlay.name()))
            // The group covers the output, so it takes no pointer itself: the pick skips a node with `input` off and still
            // tests its children, which is what lets the pointer reach what is under and beside a card.
            .and_then(|()| self.stage.set(group, "clip", Val::Bool(true)))
            // The group covers the output, so it takes no pointer itself: the pick skips a node with `input` off and still
            // tests its children, which is what lets the pointer reach what is under and beside a card.
            .and_then(|()| self.stage.set(group, "input", Val::Bool(false)))
            .map(|()| self.place_node(group, rect))
            .and_then(|()| self.stage.insert_top(group));
        if let Err(error) = made {
            self.log(
                Level::Warn,
                &format!("shell: the card layer could not be set up: {error}"),
            );
            let _ = self.stage.destroy(group);
            return None;
        }
        self.cards.insert(output.id, Cards { group, rect });
        Some(group)
    }

    /// The catcher layer of `output`, made if there is none. Returns the group the popups go in.
    fn ensure_layer(&mut self, output: &OutputInfo) -> Option<Nid> {
        if let Some(layer) = self.layers.get(&output.id) {
            return Some(layer.group);
        }
        let rect = Rect::new(output.x, output.y, output.width, output.height);
        let tag = if output.connector.is_empty() {
            format!("{}", output.id.0)
        } else {
            output.connector.clone()
        };
        let group = match self.stage.create_group(&format!("bingux-popups {tag}")) {
            Ok(node) => node,
            Err(error) => {
                self.log(
                    Level::Warn,
                    &format!("shell: the popup layer could not be made: {error}"),
                );
                return None;
            }
        };
        let catcher = match self
            .stage
            .create_buffer(&format!("bingux-popups-catcher {tag}"))
        {
            Ok(node) => node,
            Err(error) => {
                self.log(
                    Level::Warn,
                    &format!("shell: the popup catcher could not be made: {error}"),
                );
                let _ = self.stage.destroy(group);
                return None;
            }
        };
        let transparent = [0u8; 4];
        let made = self
            .stage
            .set(group, "band", Val::from(Band::Overlay.name()))
            .and_then(|()| self.stage.set(group, "input_mode", Val::from("capture")))
            // The group covers the output and takes no pointer itself, as the cards' group does: the catcher in it takes the
            // presses while a card is open, and while every card is fading out the pick goes past the group to what is under
            // it (`sync_catcher`). A group with `input` on would take those presses itself, and nothing would answer them.
            .and_then(|()| self.stage.set(group, "input", Val::Bool(false)))
            .and_then(|()| self.stage.set(catcher, "width", Val::Num(rect.width)))
            .and_then(|()| self.stage.set(catcher, "height", Val::Num(rect.height)))
            .and_then(|()| self.stage.set(catcher, "label", Val::from("")))
            .and_then(|()| {
                self.stage.set_pixels(
                    catcher,
                    &Picture {
                        width: 1,
                        height: 1,
                        rows: &transparent,
                        damage: &[],
                    },
                )
            })
            .map(|()| self.place_node(group, rect))
            .and_then(|()| self.stage.insert_top(group))
            .and_then(|()| self.stage.insert_into(catcher, group));
        if let Err(error) = made {
            self.log(
                Level::Warn,
                &format!("shell: the popup layer could not be set up: {error}"),
            );
            let _ = self.stage.destroy(group);
            return None;
        }
        self.layers.insert(
            output.id,
            Layer {
                group,
                catcher,
                rect,
                catching: true,
            },
        );
        Some(group)
    }

    /// Keeps each catcher the size of its output.
    fn fit_layers(&mut self, live: &[OutputInfo]) {
        let gone: Vec<Nid> = self
            .layers
            .keys()
            .copied()
            .filter(|id| !live.iter().any(|o| o.id == *id))
            .collect();
        for output in gone {
            if let Some(layer) = self.layers.remove(&output) {
                self.destroy_layer(&layer);
            }
        }
        for output in live {
            let rect = Rect::new(output.x, output.y, output.width, output.height);
            let Some(layer) = self.layers.get_mut(&output.id) else {
                continue;
            };
            if layer.rect == rect {
                continue;
            }
            layer.rect = rect;
            let (group, catcher) = (layer.group, layer.catcher);
            self.place_node(group, rect);
            let _ = self.stage.set(catcher, "width", Val::Num(rect.width));
            let _ = self.stage.set(catcher, "height", Val::Num(rect.height));
        }
        let gone: Vec<Nid> = self
            .cards
            .keys()
            .copied()
            .filter(|id| !live.iter().any(|o| o.id == *id))
            .collect();
        for output in gone {
            if let Some(cards) = self.cards.remove(&output) {
                let _ = self.stage.destroy(cards.group);
            }
        }
        for output in live {
            let rect = Rect::new(output.x, output.y, output.width, output.height);
            let Some(cards) = self.cards.get_mut(&output.id) else {
                continue;
            };
            if cards.rect == rect {
                continue;
            }
            cards.rect = rect;
            let group = cards.group;
            self.place_node(group, rect);
        }
    }

    /// Takes a popup layer out of the tree: the catcher first, then its group. The catcher is destroyed on its own, and not only
    /// with its parent, so the stage forgets it: a node that left with its parent is reported gone later, by which time the
    /// compositor may have given its id to the next layer's catcher, and that report would close the next layer's popups.
    fn destroy_layer(&mut self, layer: &Layer) {
        let _ = self.stage.destroy(layer.catcher);
        let _ = self.stage.destroy(layer.group);
    }

    fn drop_layer_if_unused(&mut self, output: Nid) {
        if !self
            .popups
            .iter()
            .any(|p| p.output == output && !p.spec.free)
            && let Some(layer) = self.layers.remove(&output)
        {
            self.destroy_layer(&layer);
        }
        if !self
            .popups
            .iter()
            .any(|p| p.output == output && p.spec.free)
            && let Some(cards) = self.cards.remove(&output)
        {
            let _ = self.stage.destroy(cards.group);
        }
    }

    /// Makes the catcher of `output` take input while a card of its layer is open, and let it through while every card of it is
    /// fading out. A card that is going takes no input ([`close_popup`](Self::close_popup)), so without this the click after an
    /// outside click that closed a menu would land on the empty catcher for the length of the fade, and close nothing and open
    /// nothing.
    fn sync_catcher(&mut self, output: Nid) {
        let catching = self
            .popups
            .iter()
            .any(|p| p.output == output && p.is_open() && !p.spec.free);
        let Some(layer) = self.layers.get_mut(&output) else {
            return;
        };
        if layer.catching == catching {
            return;
        }
        layer.catching = catching;
        let catcher = layer.catcher;
        if let Err(error) = self.stage.set(catcher, "input", Val::Bool(catching)) {
            self.log(
                Level::Warn,
                &format!("shell: the popup catcher could not be switched: {error}"),
            );
        }
    }

    /// Closes a popup and the popups opened from it. With a motion it fades out first, then the compositor's `track_ended` (or
    /// a deadline) removes it.
    pub fn close_popup(&mut self, id: PopupId, now: Instant) {
        let children: Vec<PopupId> = self
            .popups
            .iter()
            .filter(|p| p.spec.parent == Some(id) && p.is_open())
            .map(|p| p.id)
            .collect();
        for child in children {
            self.close_popup(child, now);
        }
        let Some(popup) = self.popups.iter_mut().find(|p| p.id == id && p.is_open()) else {
            return;
        };
        popup.phase = Phase::Closing;
        popup.opening = None;
        let (node, motion, output) = (popup.node, popup.spec.motion, popup.output);
        let _ = self.stage.set(node, "input", Val::Bool(false));
        self.input.forget_node(node);
        self.sync_catcher(output);
        self.refocus();
        match motion.filter(|motion| motion.closing().0 > 0.0) {
            Some(motion) => {
                let (seconds, curve) = motion.closing();
                self.animate(
                    node,
                    &Motion {
                        property: "opacity",
                        to: 0.0,
                        seconds,
                        delay: 0.0,
                        curve,
                    },
                );
                let grace = Duration::from_secs_f64(seconds) + CLOSE_GRACE;
                self.deadlines.push((now + grace, Deadline::Remove(id)));
            }
            None => self.finish_close(id),
        }
    }

    /// Closes every popup.
    pub fn close_all_popups(&mut self, now: Instant) {
        let open: Vec<PopupId> = self
            .popups
            .iter()
            .filter(|p| p.is_open() && !p.spec.free)
            .map(|p| p.id)
            .collect();
        for id in open {
            self.close_popup(id, now);
        }
    }

    /// Replaces the window views of popup `id` with `views`: a holder node scaled to the view's place, and under it a `view`
    /// of the window. A node of no size scales about its corner, so the window's top left stays at the place's.
    fn apply_views(&mut self, id: PopupId, views: &[WindowView]) {
        let Some(at) = self.popups.iter().position(|p| p.id == id && p.is_open()) else {
            return;
        };
        let parent = self.popups[at].node;
        for node in std::mem::take(&mut self.popups[at].views).iter().rev() {
            let _ = self.stage.destroy(*node);
        }
        let mut made = Vec::new();
        for (index, view) in views.iter().enumerate() {
            match self.make_view(parent, index, view) {
                Ok(nodes) => made.extend(nodes),
                Err(error) => self.log(
                    Level::Warn,
                    &format!("shell: a window view could not be made: {error}"),
                ),
            }
        }
        if let Some(popup) = self.popups.iter_mut().find(|p| p.id == id) {
            popup.views = made;
        }
    }

    fn make_view(
        &mut self,
        parent: Nid,
        index: usize,
        view: &WindowView,
    ) -> crate::stage::Result<[Nid; 2]> {
        let scale = if view.size.0 > 0.0 {
            view.rect.width / view.size.0
        } else {
            1.0
        };
        let holder = self
            .stage
            .create_group(&format!("bingux-window-view {index}"))?;
        let shown = self
            .stage
            .set(holder, "x", Val::Num(view.rect.x))
            .and_then(|()| self.stage.set(holder, "y", Val::Num(view.rect.y)))
            .and_then(|()| {
                self.stage
                    .set(holder, "scale", Val::List(vec![scale, scale, 1.0]))
            })
            .and_then(|()| self.stage.set(holder, "input", Val::Bool(false)))
            .and_then(|()| self.stage.insert_into(holder, parent));
        if let Err(error) = shown {
            let _ = self.stage.destroy(holder);
            return Err(error);
        }
        let picture = match self.stage.create_view(&format!("bingux-window {index}")) {
            Ok(picture) => picture,
            Err(error) => {
                let _ = self.stage.destroy(holder);
                return Err(error);
            }
        };
        let set = self
            .stage
            .set(picture, "width", Val::Num(view.size.0))
            .and_then(|()| self.stage.set(picture, "height", Val::Num(view.size.1)))
            .and_then(|()| self.stage.set(picture, "source", Val::Node(view.window)))
            .and_then(|()| {
                self.stage
                    .set(picture, "corner_radius", Val::Num(view.radius))
            })
            .and_then(|()| self.stage.set(picture, "transparent", Val::Bool(true)))
            .and_then(|()| self.stage.set(picture, "input", Val::Bool(false)))
            .and_then(|()| self.stage.insert_into(picture, holder));
        if let Err(error) = set {
            let _ = self.stage.destroy(picture);
            let _ = self.stage.destroy(holder);
            return Err(error);
        }
        Ok([holder, picture])
    }

    fn finish_close(&mut self, id: PopupId) {
        let Some(at) = self.popups.iter().position(|p| p.id == id) else {
            return;
        };
        let popup = self.popups.remove(at);
        self.deadlines
            .retain(|(_, Deadline::Remove(other))| *other != id);
        for node in popup.views.iter().rev() {
            let _ = self.stage.destroy(*node);
        }
        self.drop_pane(popup.node);
        if let Some(group) = popup.wrapper {
            let _ = self.stage.destroy(group);
        }
        self.refocus();
        self.drop_layer_if_unused(popup.output);
        // An open card can end here without a close first (its node left the tree): the catcher follows what is still open.
        self.sync_catcher(popup.output);
        if let Some(on_close) = &popup.spec.hooks.on_close {
            on_close();
        }
    }

    fn run_deadlines(&mut self, now: Instant) {
        let due: Vec<PopupId> = self
            .deadlines
            .iter()
            .filter(|(at, _)| *at <= now)
            .map(|(_, Deadline::Remove(id))| *id)
            .collect();
        self.deadlines.retain(|(at, _)| *at > now);
        for id in due {
            self.finish_close(id);
        }
    }

    /// Gives the keyboard and the grab to the topmost popup that wants them, and gives them back when none does. The focus
    /// goes back only if it is still the popup's: a user who clicked a window meanwhile keeps that window.
    fn refocus(&mut self) {
        let preferred = self
            .focus
            .preferred
            .filter(|node| self.popups.iter().any(|p| p.node == *node && p.is_open()));
        self.focus.preferred = preferred;
        let popup_top = preferred.or_else(|| {
            self.popups
                .iter()
                .rev()
                .find(|p| p.is_open() && p.spec.keyboard)
                .map(|p| p.node)
        });
        // A surface whose content wants the keyboard (a text field has the focus) has it when no popup does.
        let top = popup_top.or_else(|| {
            self.panes
                .iter()
                .find(|(node, pane)| {
                    pane.content.wants_keyboard() && !self.popups.iter().any(|p| p.node == **node)
                })
                .map(|(node, _)| *node)
        });
        match (top, self.focus.keyboard) {
            (Some(node), Keyboard::Free) => {
                let before = self.stage.focus();
                self.take_keyboard(node, before);
            }
            (Some(node), Keyboard::Held { before, holder, .. }) if holder != node => {
                self.take_keyboard(node, before)
            }
            (None, Keyboard::Held { before, holder, .. }) => {
                let current = self.stage.focus();
                if (current.is_none() || current == Some(holder))
                    && let Err(error) = self.stage.set_focus(before)
                {
                    self.log(
                        Level::Warn,
                        &format!("shell: the keyboard could not be given back: {error}"),
                    );
                }
                self.focus.keyboard = Keyboard::Free;
                self.input.release_keyboard();
            }
            _ => {}
        }
        let wanted = self
            .popups
            .iter()
            .rev()
            .find(|p| p.is_open() && p.spec.grab)
            .map(|p| p.node);
        if wanted == self.focus.grab.map(|(_, node)| node) {
            return;
        }
        if let Some((grab, _)) = self.focus.grab.take() {
            self.stage.release(grab);
        }
        if let Some(node) = wanted {
            match self.stage.grab(node, GrabScope::Keyboard) {
                Ok(grab) => self.focus.grab = Some((grab, node)),
                Err(error) => self.log(
                    Level::Warn,
                    &format!("shell: the keyboard grab was refused: {error}"),
                ),
            }
        }
    }

    fn take_keyboard(&mut self, node: Nid, before: Option<Nid>) {
        let mut laps = timing::Laps::begin();
        let focused = self.stage.set_focus(Some(node));
        laps.lap("set_focus");
        match focused {
            Ok(()) => {
                let answer = self.ask_answer(0);
                laps.lap("flush");
                if let Some(line) = laps.line("shell-laps keyboard", timing::LAPS_FLOOR) {
                    self.log(Level::Info, &line);
                }
                self.focus.keyboard = Keyboard::Held {
                    before,
                    holder: node,
                    answer,
                };
                self.input.release_keyboard();
            }
            Err(error) => self.log(
                Level::Warn,
                &format!("shell: the keyboard could not be taken: {error}"),
            ),
        }
    }

    /// Asks the stage to tell when the compositor has answered what was written so far, `again` times after the first write.
    fn ask_answer(&mut self, again: u8) -> Answer {
        let token = self.focus.next_token;
        self.focus.next_token += 1;
        match self.stage.when_answered(token) {
            Ok(()) => Answer::Awaited { token, again },
            Err(error) => {
                self.log(
                    Level::Warn,
                    &format!("shell: the answer to the keyboard cannot be waited for: {error}"),
                );
                Answer::Missing
            }
        }
    }

    /// The compositor answered everything written up to the request `token`. If that was the write that gave a popup the
    /// keyboard and the seat's focus is the popup's node, the popup is told; if the compositor did not keep the focus, the host
    /// writes it again.
    fn keyboard_answered(&mut self, token: u64) {
        let Keyboard::Held {
            before,
            holder,
            answer:
                Answer::Awaited {
                    token: asked,
                    again,
                },
        } = self.focus.keyboard
        else {
            return;
        };
        if asked != token {
            return;
        }
        let focus = self.stage.focus();
        let answer = if focus == Some(holder) {
            Answer::Held
        } else if again < KEYBOARD_ATTEMPTS {
            self.log(
                Level::Warn,
                &format!("shell: the compositor did not keep the keyboard on node {}; it is written again", holder.0),
            );
            match self.stage.set_focus(Some(holder)) {
                Ok(()) => self.ask_answer(again + 1),
                Err(error) => {
                    self.log(
                        Level::Warn,
                        &format!("shell: the keyboard could not be taken again: {error}"),
                    );
                    Answer::Missing
                }
            }
        } else {
            self.log(
                Level::Warn,
                &format!(
                    "shell: the compositor did not give the keyboard to node {}",
                    holder.0
                ),
            );
            Answer::Missing
        };
        self.focus.keyboard = Keyboard::Held {
            before,
            holder,
            answer,
        };
        if answer == Answer::Held {
            let hook = self
                .popups
                .iter()
                .find(|p| p.node == holder && p.is_open())
                .and_then(|p| p.spec.hooks.on_keyboard.clone());
            if let Some(hook) = hook {
                hook();
            }
        }
    }

    // ---- painting ---------------------------------------------------------------------------------------------------

    /// Paints every pane that owes a frame, and, with `scheduled`, every pane whose content says its next frame is due.
    /// Returns whether the turn has more to do: a picture was written, or a node was found to be gone and was settled.
    fn paint(&mut self, now: Instant, scheduled: bool) -> bool {
        let nodes: Vec<Nid> = self
            .panes
            .iter()
            .filter(|(_, pane)| {
                pane.owed != Owed::Nothing
                    || (scheduled
                        && pane
                            .content
                            .next_frame_due()
                            .is_some_and(|due| due <= now + DUE_SLACK))
            })
            .map(|(node, _)| *node)
            .collect();
        let mut wrote = false;
        let mut opened: Vec<(Nid, Opening)> = Vec::new();
        let mut lost = Vec::new();
        let mut refused = false;
        self.deferred = false;
        // Each pane that is to be painted ticks first, and what the ticks ask of the host about the rectangle of a card (another size
        // or place) is served before any picture is drawn: the picture is then drawn for the size it is written with, in this turn, and
        // not in the next, where the card would already be asking for a size a little further on. The rest of what they ask (a card
        // shown, a popup opened, a motion) waits for the turn's pictures, as it always did: a card shown before the picture a
        // turn left for the next would be shown empty.
        for node in &nodes {
            if let Some(pane) = self.panes.get_mut(node) {
                let tick_started = Instant::now();
                pane.content.tick(now);
                self.timing.part(Part::Tick, tick_started);
            }
        }
        let served_started = Instant::now();
        let served = self.serve_geometry();
        self.timing.part(Part::Requests, served_started);
        for node in nodes {
            // A turn paints what fits its slice and leaves the rest owed: other plugins share the thread. The first pane of a turn
            // is always painted, so a picture bigger than the slice still gets made.
            if self.turn_pixels > 0
                && (self.turn_pixels >= timing::PIXELS_PER_TURN
                    || self.timing.elapsed() >= timing::SLICE)
            {
                self.deferred = true;
                break;
            }
            let Some(pane) = self.panes.get_mut(&node) else {
                continue;
            };
            let owed = std::mem::replace(&mut pane.owed, Owed::Nothing);
            // A root made in this turn, or a tick that took long, has used the slice: its first frame (layout and paint) is the
            // next turn's, so a first root costs two turns of a few milliseconds each and not one of the sum. Once per pane.
            if !pane.rested && self.timing.elapsed() >= timing::SLICE {
                pane.rested = true;
                pane.owed = owed;
                self.deferred = true;
                break;
            }
            pane.rested = false;
            let render_started = Instant::now();
            let damage = if pane.draws {
                pane.content.render(&mut pane.frame)
            } else {
                Damage::none()
            };
            let render = render_started.elapsed();
            let label = pane.content.label();
            if label != pane.label {
                pane.label.clone_from(&label);
                let _ = self.stage.set(node, "label", Val::Text(label));
            }
            if damage.is_empty() && owed != Owed::Whole {
                self.timing.rendered(render, timing::take_stages());
                continue;
            }
            let rects = if owed == Owed::Whole {
                Vec::new()
            } else {
                clean_damage(&damage, &pane.frame)
            };
            if probe::enabled() && pane.draws {
                probe::stamp(&mut pane.frame);
            }
            let picture = Picture {
                width: pane.frame.width(),
                height: pane.frame.height(),
                rows: pane.frame.rows(),
                damage: &rects,
            };
            let write_started = Instant::now();
            let write_cpu = timing::thread_cpu();
            let written = self.stage.set_pixels(node, &picture);
            let write_cpu = timing::thread_cpu().saturating_sub(write_cpu);
            self.turn_pixels += u64::from(picture.width) * u64::from(picture.height);
            let parts = Painted {
                render,
                stages: timing::take_stages(),
                write: write_started.elapsed(),
                write_cpu,
                pixels: picture_pixels(&picture),
                picture: u64::from(picture.width) * u64::from(picture.height),
            };
            if let Some(first) = self.timing.painted(node, &parts) {
                self.stage.log(
                    Level::Info,
                    &format!("shell-first-paint {}", first.line(node)),
                );
            }
            match written {
                Ok(()) => {
                    if self.timing.every() {
                        self.stage.log(
                            Level::Info,
                            &format!(
                                "shell-write turn={} mono_us={} node={} picture={}x{} scale={} render_us={} damage_px={}",
                                self.turn,
                                timing::mono_us(),
                                node.0,
                                picture.width,
                                picture.height,
                                pane.scale,
                                parts.render.as_micros(),
                                parts.pixels
                            ),
                        );
                    }
                    // A size that was asked for goes out with the picture drawn for it, in one transaction.
                    if let Some(popup) = self
                        .popups
                        .iter_mut()
                        .find(|popup| popup.node == node && popup.size_pending)
                    {
                        popup.size_pending = false;
                        let place = std::mem::take(&mut popup.place_pending);
                        let moving = std::mem::take(&mut popup.moving);
                        let rect = popup.rect;
                        let origin = popup.clip_origin.unwrap_or_else(|| {
                            self.outputs
                                .iter()
                                .find(|o| o.id == popup.output)
                                .map_or((0.0, 0.0), |o| (o.x, o.y))
                        });
                        let writes = [
                            ("width", rect.width, true),
                            ("height", rect.height, true),
                            ("x", rect.x - origin.0, place && !moving.0),
                            ("y", rect.y - origin.1, place && !moving.1),
                        ];
                        for (property, value) in writes
                            .into_iter()
                            .filter(|write| write.2)
                            .map(|(property, value, _)| (property, value))
                        {
                            if let Err(error) = self.stage.set(node, property, Val::Num(value)) {
                                self.stage.log(
                                    Level::Warn,
                                    &format!("shell: a popup could not be resized: {error}"),
                                );
                            }
                        }
                        if self.timing.every() {
                            self.stage.log(
                                Level::Info,
                                &format!(
                                    "shell-write turn={} mono_us={} node={} size={}x{}",
                                    self.turn,
                                    timing::mono_us(),
                                    node.0,
                                    rect.width,
                                    rect.height
                                ),
                            );
                        }
                    }
                    wrote = true;
                    // A popup's motion starts with the picture it plays on.
                    let waiting = self
                        .popups
                        .iter_mut()
                        .find(|popup| popup.node == node && popup.is_open());
                    if let Some(opening) = waiting.and_then(|popup| popup.opening.take()) {
                        opened.push((node, opening));
                    }
                }
                // The node is gone for good: writing again can only fail again, so the picture is not owed any more.
                Err(error) if error.is_gone() => lost.push(node),
                Err(error) => {
                    // The first refusal of a run is a warning; the tries after it, a second apart at most, are only noted.
                    let level = if self.retry_wait.is_zero() {
                        Level::Warn
                    } else {
                        Level::Info
                    };
                    self.stage.log(
                        level,
                        &format!("shell: a picture could not be written: {error}"),
                    );
                    pane.owed = Owed::Whole;
                    refused = true;
                }
            }
        }
        // A picture that was refused is owed still, and nothing else may be coming to wake the shell for it.
        if refused {
            self.retry_wait = (self.retry_wait * 2).clamp(RETRY_FIRST, RETRY_LAST);
            self.retry_at = Some(now + self.retry_wait);
        } else if wrote {
            self.retry_wait = Duration::ZERO;
        }
        for (node, opening) in opened {
            self.play_opening(node, &opening);
        }
        let settled = !lost.is_empty();
        for node in lost {
            self.node_gone(node, now);
        }
        wrote || settled || served
    }

    /// Starts the opening of a popup whose first picture has just been written: the fade, the zoom and the slide on its node.
    ///
    /// The card was made invisible, at the start of its motion, to wait for this. A write the compositor refuses must not leave it
    /// so: each track that cannot be played lands its end value at once, so the card is shown whole, without its motion, and never
    /// stays at its start while its opener thinks it is up.
    fn play_opening(&mut self, node: Nid, opening: &Opening) {
        if self.timing.every() {
            self.stage.log(
                Level::Info,
                &format!(
                    "shell-popup-open turn={} mono_us={} node={}",
                    self.turn,
                    timing::mono_us(),
                    node.0
                ),
            );
        }
        let motion = opening.motion;
        if let Some(from) = opening.zoom {
            let played = self.zoom(
                node,
                &Zoom {
                    from,
                    to: 1.0,
                    seconds: motion.seconds,
                    delay: 0.0,
                    curve: motion.curve,
                },
            );
            if !played {
                let _ = self
                    .stage
                    .set(node, "scale", Val::List(vec![1.0, 1.0, 1.0]));
            }
        }
        let tracks = [(node, "opacity", Some(1.0)), (node, "y", opening.y)];
        for (target, property, to) in tracks {
            let Some(to) = to else { continue };
            let played = self.animate(
                target,
                &Motion {
                    property,
                    to,
                    seconds: motion.seconds,
                    delay: 0.0,
                    curve: motion.curve,
                },
            );
            if !played {
                let _ = self.stage.set(target, property, Val::Num(to));
            }
        }
        if let Some((entrance, to)) = opening.entrance {
            let played = self.animate(
                node,
                &Motion {
                    property: "x",
                    to,
                    seconds: entrance.seconds,
                    delay: 0.0,
                    curve: entrance.curve,
                },
            );
            if !played {
                let _ = self.stage.set(node, "x", Val::Num(to));
            }
        }
    }
}

/// The pixels a write names: the area of its damage, or the whole picture when it lists none.
fn picture_pixels(picture: &Picture<'_>) -> u64 {
    if picture.damage.is_empty() {
        u64::from(picture.width) * u64::from(picture.height)
    } else {
        picture
            .damage
            .iter()
            .map(|rect| u64::from(rect[2]) * u64::from(rect[3]))
            .sum()
    }
}

/// The point of a popup card's own box its scale grows from, as fractions of the box: the edge it hangs from. A card that opens
/// below its anchor (or beside it) hangs from its top edge and one that rises above its anchor from its bottom edge; a card on
/// the right of its anchor hangs from its left edge, one on the left from its right edge, and any other from the middle of the
/// edge. `rises` is the same test the slide uses to pick its direction.
fn popup_pivot(side: Side, rises: bool) -> (f64, f64) {
    let x = match side {
        Side::Right => 0.0,
        Side::Left => 1.0,
        Side::Below | Side::Above => 0.5,
    };
    (x, if rises { 1.0 } else { 0.0 })
}

/// The rectangle of the frame that clips a surface on `output`: the output less the margin, or the output itself.
fn frame_rect(clip: Option<Margin>, output: &OutputInfo) -> Rect {
    let margin = clip.unwrap_or_default();
    Rect::new(
        output.x + f64::from(margin.left),
        output.y + f64::from(margin.top),
        (output.width - f64::from(margin.left) - f64::from(margin.right)).max(0.0),
        (output.height - f64::from(margin.top) - f64::from(margin.bottom)).max(0.0),
    )
}

/// Where a surface's node is written: its rectangle `rect` (global pixels) in the pixels of the frame at `origin` when it has
/// one, moved by `offset`.
fn shifted(rect: Rect, origin: Option<(f64, f64)>, offset: (f64, f64)) -> Rect {
    let (ox, oy) = origin.unwrap_or((0.0, 0.0));
    Rect::new(
        rect.x - ox + offset.0,
        rect.y - oy + offset.1,
        rect.width,
        rect.height,
    )
}

/// Sizes a pane for `size` logical pixels at `scale`, makes its picture, and tells its content.
fn configure(pane: &mut Pane, size: (f64, f64), scale: f64, caps: &Caps) {
    let (width, height, effective) = if pane.draws {
        place::picture_size(size.0, size.1, scale)
    } else {
        // A click catcher's picture is one transparent pixel, stretched over its node.
        (1, 1, scale)
    };
    pane.requested = scale;
    pane.scale = effective;
    pane.logical = size;
    if pane.frame.width() != width || pane.frame.height() != height {
        pane.frame = Frame::new(width, height);
    }
    pane.owed = Owed::Whole;
    pane.content.resize(size.0, size.1, effective, caps);
}

/// The damage to send: inside the picture, no empty rectangle, at most [`MOST_DAMAGE`] of them (more become the one rectangle
/// that holds them all), and nothing at all when it covers the whole picture, which is what an empty list says.
fn clean_damage(damage: &Damage, frame: &Frame) -> Vec<[u32; 4]> {
    clean_rects(damage.0.iter().copied(), frame.width(), frame.height())
}

/// [`clean_damage`] for rectangles that are not a content's [`Damage`].
fn clean_rects(rects: impl Iterator<Item = [u32; 4]>, width: u32, height: u32) -> Vec<[u32; 4]> {
    let mut rects: Vec<[u32; 4]> = rects
        .filter_map(|[x, y, w, h]| {
            let right = x.saturating_add(w).min(width);
            let bottom = y.saturating_add(h).min(height);
            (x < right && y < bottom).then(|| [x, y, right - x, bottom - y])
        })
        .collect();
    if rects.len() > MOST_DAMAGE {
        let left = rects.iter().map(|r| r[0]).min().unwrap_or(0);
        let top = rects.iter().map(|r| r[1]).min().unwrap_or(0);
        let right = rects.iter().map(|r| r[0] + r[2]).max().unwrap_or(width);
        let bottom = rects.iter().map(|r| r[1] + r[3]).max().unwrap_or(height);
        rects = vec![[left, top, right - left, bottom - top]];
    }
    if rects.contains(&[0, 0, width, height]) {
        return Vec::new();
    }
    rects
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_popup_closes_as_it_opened_unless_it_says_otherwise() {
        let mut motion = PopupMotion {
            seconds: 0.16,
            curve: Curve::OutCubic,
            slide: 0.0,
            close: None,
        };
        assert_eq!(motion.closing(), (0.16, Curve::OutCubic));
        motion.close = Some((0.12, Curve::Linear));
        assert_eq!(motion.closing(), (0.12, Curve::Linear));
    }

    #[test]
    fn damage_is_clipped_merged_and_dropped_when_it_covers_everything() {
        let frame = Frame::new(100, 40);
        let clean = |rects: Vec<[u32; 4]>| clean_damage(&Damage(rects), &frame);
        assert_eq!(clean(vec![[10, 10, 20, 20]]), vec![[10, 10, 20, 20]]);
        assert_eq!(
            clean(vec![[90, 30, 50, 50]]),
            vec![[90, 30, 10, 10]],
            "clipped to the picture"
        );
        assert!(
            clean(vec![[200, 0, 5, 5], [0, 0, 0, 9]]).is_empty(),
            "outside or empty rectangles go"
        );
        assert!(
            clean(vec![[0, 0, 100, 40]]).is_empty(),
            "the whole picture is the empty list"
        );
        let many: Vec<[u32; 4]> = (0..70).map(|i| [i, 0, 1, 1]).collect();
        assert_eq!(
            clean(many),
            vec![[0, 0, 70, 1]],
            "over 64 become the box that holds them"
        );
    }
}
