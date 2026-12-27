//! The compositor's tree, as the host uses it.
//!
//! [`Stage`] is the narrow set of tree operations a surface needs: make and place `buffer` nodes, write properties and
//! effects, hand over pixels, move the keyboard focus and the input grab, and read the events the compositor sent.
//! [`GnoblinStage`](crate::GnoblinStage) implements it over the plugin SDK. The contract tests implement it over
//! Gnoblin's test compositor (`gnoblin-testkit`), because a plugin crate cannot load itself into the core in-process:
//! `gnoblin-core-impl` is sealed against Rust dependents (see `docs/desktop-testing.md`, "Gnoblin gaps").
//!
//! Everything here is plain data. A [`Stage`] never calls back into the host: it queues what the compositor said, and the
//! host reads it with [`Stage::take_events`].

use std::fmt;

/// A node's id. The compositor never reuses one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Nid(pub u64);

/// A value a property takes.
#[derive(Clone, Debug, PartialEq)]
pub enum Val {
    /// A boolean (`input`, `visible`).
    Bool(bool),
    /// A number (`x`, `width`, `opacity`, `corner_radius`).
    Num(f64),
    /// Text (`band`, `name`, `label`).
    Text(String),
    /// A reference to another node (the seat's `focus`).
    Node(Nid),
    /// A list of numbers (`scale`, `rotation`).
    List(Vec<f64>),
}

impl From<bool> for Val {
    fn from(value: bool) -> Self {
        Self::Bool(value)
    }
}

impl From<f64> for Val {
    fn from(value: f64) -> Self {
        Self::Num(value)
    }
}

impl From<&str> for Val {
    fn from(value: &str) -> Self {
        Self::Text(value.to_owned())
    }
}

impl From<String> for Val {
    fn from(value: String) -> Self {
        Self::Text(value)
    }
}

impl From<Nid> for Val {
    fn from(value: Nid) -> Self {
        Self::Node(value)
    }
}

/// Why a tree operation was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The compositor said no (a value the schema rejects, a parent that cannot take a child): the host logs it.
    Refused,
    /// The node the call named is not in the tree (any more). The compositor never reuses a node's id, so no later write to it
    /// can succeed: a host that gets this stops writing to the node.
    NodeGone,
}

/// A tree operation failed. The text says which and why; the host logs it and carries on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StageError {
    text: String,
    kind: Refusal,
}

impl StageError {
    /// A refusal the host can do nothing about but log.
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            kind: Refusal::Refused,
        }
    }

    /// A refusal because the node is not in the tree.
    pub fn gone(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            kind: Refusal::NodeGone,
        }
    }

    /// Why the call was refused.
    pub fn kind(&self) -> Refusal {
        self.kind
    }

    /// Whether the node the call named is gone from the tree.
    pub fn is_gone(&self) -> bool {
        self.kind == Refusal::NodeGone
    }
}

impl fmt::Display for StageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text)
    }
}

impl std::error::Error for StageError {}

/// What a [`Stage`] call returns.
pub type Result<T, E = StageError> = std::result::Result<T, E>;

/// An output (a `screen` node) as the host reads it.
#[derive(Clone, Debug, PartialEq)]
pub struct OutputInfo {
    /// The screen node.
    pub id: Nid,
    /// The connector (`HDMI-A-1`), empty when the compositor names none.
    pub connector: String,
    /// Left edge in logical pixels.
    pub x: f64,
    /// Top edge in logical pixels.
    pub y: f64,
    /// Width in logical pixels.
    pub width: f64,
    /// Height in logical pixels.
    pub height: f64,
    /// Device pixels per logical pixel (`output_scale`).
    pub scale: f64,
    /// Whether the output is on.
    pub enabled: bool,
    /// Whether it is the primary output.
    pub primary: bool,
}

/// A colour as straight (not premultiplied) bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgba {
    /// Red.
    pub r: u8,
    /// Green.
    pub g: u8,
    /// Blue.
    pub b: u8,
    /// Alpha.
    pub a: u8,
}

impl Rgba {
    /// A colour.
    pub const fn new(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    /// `#rrggbbaa`, the spelling effects take.
    pub fn hex(self) -> String {
        format!("#{:02x}{:02x}{:02x}{:02x}", self.r, self.g, self.b, self.a)
    }
}

/// How a timed write plays: the compositor interpolates linearly between `samples`, spread evenly over `seconds`.
#[derive(Clone, Debug, PartialEq)]
pub struct Timed {
    /// Duration in seconds, above zero.
    pub seconds: f64,
    /// Seconds the start value is held first.
    pub delay: f64,
    /// Progress samples: first 0, last 1, at least two. A sample may overshoot.
    pub samples: Vec<f64>,
}

/// One pass of a `program` effect, as the blur plugin writes them.
#[derive(Clone, Debug, PartialEq)]
pub struct Pass {
    /// WGSL source defining `draw`.
    pub source: String,
    /// What `first(uv)` reads: `backdrop`, `content` or `pass:N`.
    pub first: String,
    /// The pass is drawn at `1 / downscale` of full resolution.
    pub downscale: u32,
    /// The numbers the source reads as `p[0]` to `p[7]`.
    pub params: Vec<f64>,
}

/// One entry of a node's `effects` list.
#[derive(Clone, Debug, PartialEq)]
pub enum Fx {
    /// A drop shadow, or an inner one with `inset`.
    Shadow {
        /// Horizontal offset in logical pixels.
        offset_x: f64,
        /// Vertical offset in logical pixels.
        offset_y: f64,
        /// Blur radius in logical pixels.
        blur: f64,
        /// How far the shadow grows before blurring.
        spread: f64,
        /// Its colour.
        colour: Rgba,
        /// Whether it lies inside the node's shape.
        inset: bool,
    },
    /// A stroke around the node's rounded shape.
    Border {
        /// Stroke width in logical pixels.
        width: f64,
        /// Distance from the edge.
        offset: f64,
        /// Its colour.
        colour: Rgba,
        /// Whether it lies inside the shape.
        inset: bool,
    },
    /// One colour filling the node's rounded shape, below its content.
    Background {
        /// The fill.
        colour: Rgba,
    },
    /// Passes that draw the glass behind the node.
    Program {
        /// The passes, in order.
        passes: Vec<Pass>,
        /// How far around the node they read, in logical pixels.
        pad: f64,
    },
}

/// One picture for a `buffer` node: premultiplied RGBA8, rows packed at `width * 4`, top-left first.
#[derive(Clone, Copy, Debug)]
pub struct Picture<'a> {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// `width * height * 4` bytes.
    pub rows: &'a [u8],
    /// What changed since the last picture as `[x, y, width, height]`; empty when everything did.
    pub damage: &'a [[u32; 4]],
}

/// Which input an [`Stage::grab`] takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GrabScope {
    /// Every key.
    Keyboard,
    /// Every button, the motion and the wheel.
    Pointer,
    /// Both.
    Both,
}

/// A held input grab. Release it with [`Stage::release`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct GrabId(pub u64);

/// A log line's weight.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    /// Worth knowing.
    Info,
    /// Something went wrong that the host recovered from.
    Warn,
}

/// What the compositor told the host since the last [`Stage::take_events`].
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// An output came, went or changed something a surface depends on.
    Outputs,
    /// A node's `buffer_scale` changed.
    BufferScale(Nid),
    /// An input event for a node the host made.
    Node(NodeEvent),
    /// A node the host made is no longer in the tree: the compositor removed it (with its parent, or by itself) or refused a write
    /// to it as `no such node`. A stage reports each node once, and `take_events` says so before any later event about it.
    NodeGone(Nid),
    /// A timed write ended.
    TrackEnded {
        /// The node.
        node: Nid,
        /// The property.
        property: String,
        /// Whether it reached its target, rather than being cut short.
        completed: bool,
    },
    /// The compositor has answered every write sent before [`Stage::when_answered`] was called with `token`: applied or refused.
    Answered(u64),
    /// An output presented a frame: when it reached the screen, in milliseconds of the monotonic clock, and the time since the frame
    /// before, in milliseconds. A stage keeps the latest one only: frames come faster than the host takes turns while it is idle.
    Frame {
        /// When the frame reached the screen.
        presented_ms: f64,
        /// The time since the frame before.
        interval_ms: f64,
    },
}

/// An input event for a node, as the compositor sends it: pointer kinds carry node-local `x`, `y`.
#[derive(Clone, Debug, PartialEq)]
pub struct NodeEvent {
    /// The node.
    pub node: Nid,
    /// `press`, `release`, `motion`, `scroll`, `enter`, `leave`, `key` or a `touch_*` kind.
    pub kind: String,
    /// Node-local x, logical pixels.
    pub x: f64,
    /// Node-local y, logical pixels.
    pub y: f64,
    /// The button of a press or release (an evdev code), or a touch point's slot.
    pub button: u64,
    /// The key's keysym name for a `key` event.
    pub key: String,
    /// What the key types.
    pub text: String,
    /// A scroll's horizontal delta.
    pub dx: f64,
    /// A scroll's vertical delta.
    pub dy: f64,
    /// Whether a key or button went down.
    pub pressed: bool,
}

/// The tree operations a surface needs.
pub trait Stage {
    /// Every output the compositor has published, in order.
    fn outputs(&mut self) -> Result<Vec<OutputInfo>>;
    /// Makes a `buffer` node called `name`, and listens for its input. It is in no parent yet.
    fn create_buffer(&mut self, name: &str) -> Result<Nid>;
    /// Makes a plain `node` called `name`, which groups children and takes a band.
    fn create_group(&mut self, name: &str) -> Result<Nid>;
    /// Makes a `view` node called `name`, which draws another node's subtree (a window) as a live picture. Its `source` is
    /// written with [`Val::Node`]. It is in no parent yet.
    fn create_view(&mut self, name: &str) -> Result<Nid>;
    /// Puts `node` under the root above everything of its band.
    fn insert_top(&mut self, node: Nid) -> Result<()>;
    /// Puts `node` under `parent`, last. `parent` is a node the host made, or any other node of the tree (a window).
    fn insert_into(&mut self, node: Nid, parent: Nid) -> Result<()>;
    /// Destroys a node and everything beneath it.
    fn destroy(&mut self, node: Nid) -> Result<()>;
    /// Writes a property.
    fn set(&mut self, node: Nid, property: &str, value: Val) -> Result<()>;
    /// Reads a numeric property, `None` when the node or the property is not there.
    fn get_num(&mut self, node: Nid, property: &str) -> Option<f64>;
    /// Writes a number as a timed write.
    fn set_timed(&mut self, node: Nid, property: &str, value: f64, timing: &Timed) -> Result<()>;
    /// Writes a list of numbers (`scale`, `rotation`) as a timed write. A stage that cannot says so, and the host logs it.
    fn set_timed_list(
        &mut self,
        node: Nid,
        property: &str,
        value: &[f64],
        timing: &Timed,
    ) -> Result<()> {
        let _ = (node, value, timing);
        Err(StageError::new(format!(
            "{property}: this stage has no timed writes of lists"
        )))
    }
    /// Replaces the node's effects.
    fn set_effects(&mut self, node: Nid, effects: &[Fx]) -> Result<()>;
    /// Hands a `buffer` node its picture.
    fn set_pixels(&mut self, node: Nid, picture: &Picture<'_>) -> Result<()>;
    /// The effect kinds the renderer draws (`shadow`, `border`, `program`, ...).
    fn effect_kinds(&mut self) -> Vec<String>;
    /// Whether the user asked for reduced motion.
    fn reduced_motion(&mut self) -> bool;
    /// The node that has the keyboard, if it is a plain node.
    fn focus(&mut self) -> Option<Nid>;
    /// Gives the keyboard to `node`; `None` gives it to nothing.
    fn set_focus(&mut self, node: Option<Nid>) -> Result<()>;
    /// Asks to be told, as [`Event::Answered`] with `token`, once the compositor has answered every write sent so far. A write
    /// is only a request until then: it may wait behind the transaction in flight, and the compositor may refuse it.
    ///
    /// # Errors
    ///
    /// The request could not be made.
    fn when_answered(&mut self, token: u64) -> Result<()>;
    /// Takes the input `scope` for `node` until [`Stage::release`].
    fn grab(&mut self, node: Nid, scope: GrabScope) -> Result<GrabId>;
    /// Ends a grab.
    fn release(&mut self, grab: GrabId);
    /// Shows the named theme cursor over the desktop; empty gives the cursor back to what is under the pointer.
    fn set_cursor(&mut self, shape: &str) -> Result<()>;
    /// Sets the room this plugin reserves along the edges of `output`, `[top, right, bottom, left]`.
    fn reserve(&mut self, output: Nid, insets: [u32; 4]) -> Result<()>;
    /// What arrived since the last call, oldest first.
    fn take_events(&mut self) -> Vec<Event>;
    /// Asks the compositor to tell the host each frame an output presents, as [`Event::Frame`], on every output it has now. A stage with
    /// no compositor behind it keeps this, which asks for nothing.
    fn watch_frames(&mut self) {}
    /// Writes a line to the session's log.
    fn log(&mut self, level: Level, message: &str);
}
