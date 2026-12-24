//! What a surface draws, and what it hears.
//!
//! [`Content`] is the seam between the host and a renderer. The host owns the node, the buffer and the schedule; the content
//! turns input into state and state into pixels. The bingux-ui embed root is one implementation (its `tick`, `render` and
//! `next_frame_due` are the three calls below); [`Placeholder`](crate::Placeholder) is another, for tests and sessions that
//! must run before a real component exists.

use std::time::Instant;

use crate::look::Caps;
use crate::stage::Nid;

/// A picture the host owns and a content paints into: premultiplied RGBA8, rows packed at `width * 4`, top-left first.
#[derive(Clone, Debug)]
pub struct Frame {
    width: u32,
    height: u32,
    rows: Vec<u8>,
    /// Set by a content whose picture is part way painted: see [`Frame::mark_unfinished`].
    unfinished: bool,
}

impl Frame {
    /// A transparent picture of `width` by `height` pixels.
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            rows: vec![0; width as usize * height as usize * 4],
            unfinished: false,
        }
    }

    /// Width in pixels.
    pub fn width(&self) -> u32 {
        self.width
    }

    /// Height in pixels.
    pub fn height(&self) -> u32 {
        self.height
    }

    /// The bytes, `width * height * 4` of them.
    pub fn rows(&self) -> &[u8] {
        &self.rows
    }

    /// The bytes, to paint into.
    pub fn rows_mut(&mut self) -> &mut [u8] {
        &mut self.rows
    }

    /// Says that the picture is part way painted: a content that paints a large picture over several turns calls this from
    /// [`Content::render`], with no damage, and the host writes nothing and comes back for the rest at the next turn. The
    /// picture is shown by the first render that does not say it.
    pub fn mark_unfinished(&mut self) {
        self.unfinished = true;
    }

    /// Whether the last render said the picture is not finished; clears it.
    pub(crate) fn take_unfinished(&mut self) -> bool {
        std::mem::take(&mut self.unfinished)
    }
}

/// The rectangles of a [`Frame`] that changed, as `[x, y, width, height]` in pixels. Empty means nothing did, and the host
/// then writes nothing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Damage(pub Vec<[u32; 4]>);

impl Damage {
    /// Nothing changed.
    pub fn none() -> Self {
        Self(Vec::new())
    }

    /// The whole picture changed.
    pub fn full(frame: &Frame) -> Self {
        Self(vec![[0, 0, frame.width(), frame.height()]])
    }

    /// Whether nothing changed.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// A pointer button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    /// The primary button (evdev `BTN_LEFT`).
    Left,
    /// The secondary button.
    Right,
    /// The wheel button.
    Middle,
    /// Any other button, by its evdev code.
    Other(u32),
}

impl Button {
    /// The button an evdev code names.
    pub fn from_code(code: u64) -> Self {
        match code {
            0x110 => Self::Left,
            0x111 => Self::Right,
            0x112 => Self::Middle,
            other => Self::Other(u32::try_from(other).unwrap_or(u32::MAX)),
        }
    }
}

/// The modifier keys held, tracked by the host from the modifier key events it hears (the compositor sends none with a key).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    /// Shift.
    pub shift: bool,
    /// Control.
    pub ctrl: bool,
    /// Alt.
    pub alt: bool,
    /// Super, the logo key.
    pub logo: bool,
}

/// A phase of a touch point.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TouchPhase {
    /// A finger went down.
    Down,
    /// It moved.
    Move,
    /// It lifted.
    Up,
    /// The compositor took it back.
    Cancel,
}

/// An input event for a content, with positions in the content's own logical pixels.
#[derive(Clone, Debug, PartialEq)]
pub enum Input {
    /// The pointer came over the content.
    PointerEnter {
        /// Horizontal position.
        x: f64,
        /// Vertical position.
        y: f64,
    },
    /// The pointer left it.
    PointerLeave,
    /// The pointer moved over it.
    PointerMove {
        /// Horizontal position.
        x: f64,
        /// Vertical position.
        y: f64,
    },
    /// A button went down or up.
    PointerButton {
        /// Horizontal position.
        x: f64,
        /// Vertical position.
        y: f64,
        /// Which button.
        button: Button,
        /// Whether it went down.
        pressed: bool,
    },
    /// The wheel or a touchpad scrolled.
    Scroll {
        /// Horizontal position.
        x: f64,
        /// Vertical position.
        y: f64,
        /// Horizontal delta.
        dx: f64,
        /// Vertical delta.
        dy: f64,
    },
    /// A key went down or up. `repeat` marks the presses the host made after the first while the key was held.
    Key {
        /// The keysym name (`Return`, `a`, `Escape`).
        key: String,
        /// What the key types, empty for a key that types nothing.
        text: String,
        /// Whether it went down.
        pressed: bool,
        /// Whether this is an auto-repeat.
        repeat: bool,
        /// The modifiers held.
        modifiers: Modifiers,
    },
    /// A touch point.
    Touch {
        /// What it did.
        phase: TouchPhase,
        /// The point's slot.
        id: u64,
        /// Horizontal position.
        x: f64,
        /// Vertical position.
        y: f64,
    },
}

/// The cursor a content wants while the pointer is over it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Cursor {
    /// The arrow.
    #[default]
    Default,
    /// A hand over something clickable.
    Pointer,
    /// An I-beam over text.
    Text,
    /// An open hand.
    Grab,
    /// A closed hand.
    Grabbing,
    /// Not allowed.
    NotAllowed,
    /// Move.
    Move,
    /// Resize left and right.
    EwResize,
    /// Resize up and down.
    NsResize,
    /// Any other CSS cursor name the content's toolkit asks for.
    Other(&'static str),
}

impl Cursor {
    /// The name the seat's `cursor_shape` takes (a CSS cursor name, as `cursor-shape-v1` spells them). The arrow is `default`,
    /// not the empty name, which gives the cursor back to the client under the pointer.
    pub fn shape(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Pointer => "pointer",
            Self::Text => "text",
            Self::Grab => "grab",
            Self::Grabbing => "grabbing",
            Self::NotAllowed => "not-allowed",
            Self::Move => "move",
            Self::EwResize => "ew-resize",
            Self::NsResize => "ns-resize",
            Self::Other(name) => name,
        }
    }
}

/// Where a content is attached: what it needs to ask the host for things later.
#[derive(Clone, Debug)]
pub struct Attach {
    /// The node a motion is played on ([`Handle::animate`](crate::Handle::animate)): the content's own buffer node, or, for
    /// a cover surface, the layer that holds its tiles.
    pub node: Nid,
    /// The node that sits in the band, which [`Handle::raise`](crate::Handle::raise) brings over the band's other nodes: the
    /// buffer node itself, or a cover surface's frame.
    pub stack: Nid,
    /// The output it is on.
    pub output: crate::stage::OutputInfo,
    /// Where its node's top left is, in global logical pixels.
    pub origin: (f64, f64),
    /// The content's rectangle in the output's own logical pixels: where its node is on the output. For a tile of a cover
    /// surface it is the piece of the output the tile draws.
    pub tile: crate::Rect,
    /// The way back to the host.
    pub handle: crate::Handle,
}

/// What a surface draws and how it reacts. The host calls it on the plugin thread only.
pub trait Content {
    /// The content's size or scale changed (and once before the first paint): `width` and `height` are logical pixels, and
    /// the next [`render`](Self::render) fills a [`Frame`] of `ceil(size * scale)` pixels. `caps` says what the renderer draws,
    /// so a content can choose its flat palette when the blur is not drawn.
    fn resize(&mut self, width: f64, height: f64, scale: f64, caps: &Caps);

    /// An input event. The host paints afterwards, so a content only records state here.
    fn input(&mut self, input: &Input);

    /// Advances animations and tasks to `now`. Called before each paint that the schedule or an input asked for.
    fn tick(&mut self, now: Instant) {
        let _ = now;
    }

    /// When the content next needs a frame without any input: `Some(now)` while an animation runs, a later instant for a
    /// delayed one, `None` when it is still. The host paints only for this, for input, and for a resize. `now` is the instant of
    /// the call: the host counts a frame as due when it is due within a couple of milliseconds of the turn's own instant, which
    /// began earlier than the call.
    fn next_frame_due(&self) -> Option<Instant>;

    /// Paints into `frame` and says what changed. Returns [`Damage::none`] when nothing did, and the host then writes no
    /// pixels.
    fn render(&mut self, frame: &mut Frame) -> Damage;

    /// The cursor to show while the pointer is over the content.
    fn cursor(&self) -> Cursor {
        Cursor::Default
    }

    /// What the picture means, as text for the node's `label` (it is not drawn).
    fn label(&self) -> String {
        String::new()
    }

    /// The output the content is on changed (its mode, scale, place or role) after the content was made. Called from the
    /// host's settle turn, once per settled burst of changes, after [`resize`](Self::resize) if the content's own size or scale
    /// changed too; the host paints the content afterwards. A content made after the change was given it in its [`Attach`].
    fn output_changed(&mut self, output: &crate::stage::OutputInfo) {
        let _ = output;
    }

    /// A timed write the host made on this content's node ended.
    fn motion_ended(&mut self, property: &str, completed: bool) {
        let _ = (property, completed);
    }

    /// A popup's content is told where its node is, once, before its first paint: what a content needs to bind the popups it
    /// opens itself ([`crate::embed::EmbedPopups::bind`]). A surface's factory is given the same [`Attach`] instead.
    fn attached(&mut self, attach: &Attach) {
        let _ = attach;
    }

    /// Gives the content a way to ask the host for a turn from another thread (a finished task has something to paint).
    fn set_waker(&mut self, waker: crate::Waker) {
        let _ = waker;
    }

    /// Whether the content wants the keyboard now (a text field has the focus). A surface is given the seat's keyboard
    /// while this is true and no popup holds it.
    fn wants_keyboard(&self) -> bool {
        false
    }
}
