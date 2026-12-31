//! What a window's frame is, as numbers: where the resize handles sit for the window's size and state, how big the bar is, and
//! which properties a change writes. No tree is touched here, so the plugin's choices are tested without a compositor.
//!
//! The bar is a bingux-ui root ([`crate::bar`]), and it lays itself out: what this model is told of it is the room it takes
//! above the window's content (`chrome`, which the root's layout gave), and it answers with the size to give the bar's node. A
//! resize writes places and sizes and draws nothing here; the root paints what changed.

/// The nodes of a frame that this model places.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Part {
    /// The bar's node: its visibility and its top are written here, its size is the host's to follow.
    Bar,
    /// One of the eight resize handles, in the order of [`Handle::ALL`].
    Handle(usize),
}

/// A value written to a property of a node.
#[derive(Clone, Debug, PartialEq)]
pub enum Prop {
    Num(f64),
    Bool(bool),
    /// A list of numbers (`pin_offset`).
    List(Vec<f64>),
    /// A list of texts (`pin`).
    Texts(Vec<String>),
}

/// One property of one node to write.
#[derive(Clone, Debug, PartialEq)]
pub struct Write {
    pub part: Part,
    pub key: &'static str,
    pub value: Prop,
}

/// What keeps a handle on a window's edges: the compositor works its rectangle out from the window's size (`pin`, `pin_offset`).
#[derive(Clone, Debug, PartialEq)]
pub struct HandlePins {
    /// The window's edges the handle keeps to: `left`, `right`, `top` and `bottom`.
    pub edges: Vec<String>,
    /// How far each lies inside the window's edge, `[left, top, right, bottom]`.
    pub offset: Vec<f64>,
    /// The handle's own place and size along what no edge fixes, `[x, y, width, height]`.
    pub own: [f64; 4],
}

/// The handles round a window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handle {
    Top,
    Bottom,
    Left,
    Right,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl Handle {
    pub const ALL: [Handle; 8] = [
        Handle::Top,
        Handle::Bottom,
        Handle::Left,
        Handle::Right,
        Handle::TopLeft,
        Handle::TopRight,
        Handle::BottomLeft,
        Handle::BottomRight,
    ];

    /// What keeps the handle on the window's edges, for a frame that starts `top` above the content and a handle that reaches
    /// `reach` logical pixels outside the window. The compositor works the handle's rectangle out from the window's size in the
    /// frame that shows the size (`pin`, `pin_offset`), and it comes to [`Handle::rect`] at every size of the window.
    pub fn pins(self, top: f64, reach: f64) -> HandlePins {
        let (edges, offset, own): (&[&str], [f64; 4], [f64; 4]) = match self {
            Handle::Top => (&["left", "right"], [0.0; 4], [0.0, top - reach, 0.0, reach]),
            Handle::Bottom => (
                &["left", "right", "bottom"],
                [0.0, 0.0, 0.0, -reach],
                [0.0, 0.0, 0.0, reach],
            ),
            Handle::Left => (
                &["left", "top", "bottom"],
                [-reach, top, 0.0, 0.0],
                [0.0, 0.0, reach, 0.0],
            ),
            Handle::Right => (
                &["right", "top", "bottom"],
                [0.0, top, -reach, 0.0],
                [0.0, 0.0, reach, 0.0],
            ),
            Handle::TopLeft => (
                &["left", "top"],
                [-reach, top - reach, 0.0, 0.0],
                [0.0, 0.0, reach, reach],
            ),
            Handle::TopRight => (
                &["right", "top"],
                [0.0, top - reach, -reach, 0.0],
                [0.0, 0.0, reach, reach],
            ),
            Handle::BottomLeft => (
                &["left", "bottom"],
                [-reach, 0.0, 0.0, -reach],
                [0.0, 0.0, reach, reach],
            ),
            Handle::BottomRight => (
                &["right", "bottom"],
                [0.0, 0.0, -reach, -reach],
                [0.0, 0.0, reach, reach],
            ),
        };
        HandlePins {
            edges: edges.iter().map(|edge| (*edge).to_owned()).collect(),
            offset: offset.to_vec(),
            own,
        }
    }

    /// The handle's rectangle in the window's coordinates, `[x, y, width, height]`: `top` is where the frame starts above the
    /// content, and the handle reaches `reach` logical pixels outside the window.
    pub fn rect(self, width: f64, height: f64, top: f64, reach: f64) -> [f64; 4] {
        let tall = height - top;
        match self {
            Handle::Top => [0.0, top - reach, width, reach],
            Handle::Bottom => [0.0, height, width, reach],
            Handle::Left => [-reach, top, reach, tall],
            Handle::Right => [width, top, reach, tall],
            Handle::TopLeft => [-reach, top - reach, reach, reach],
            Handle::TopRight => [width, top - reach, reach, reach],
            Handle::BottomLeft => [-reach, height, reach, reach],
            Handle::BottomRight => [width, height, reach, reach],
        }
    }

    /// The cursor-spec name of the resize cursor the pointer shows over the handle.
    pub fn cursor(self) -> &'static str {
        match self {
            Handle::Top => "n-resize",
            Handle::Bottom => "s-resize",
            Handle::Left => "w-resize",
            Handle::Right => "e-resize",
            Handle::TopLeft => "nw-resize",
            Handle::TopRight => "ne-resize",
            Handle::BottomLeft => "sw-resize",
            Handle::BottomRight => "se-resize",
        }
    }
}

/// What a window is, as its frame follows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Facts {
    pub width: f64,
    pub height: f64,
    pub fullscreen: bool,
    pub maximised: bool,
    pub tiled: bool,
    /// How far the handles reach outside the window (`resize-reach`).
    pub reach: f64,
    /// The room the bar takes above the window's content: the height of the chrome of the bar's root, from its layout.
    pub chrome: f64,
}

impl Facts {
    /// Neither fullscreen, maximised nor tiled: the handles resize it.
    pub fn sized(&self) -> bool {
        !self.fullscreen && !self.maximised && !self.tiled
    }
}

/// What a change of the window asks of its frame.
#[derive(Debug, Default, PartialEq)]
pub struct Update {
    /// The properties to write, in order.
    pub writes: Vec<Write>,
    /// The size to give the bar's node and its picture, `(width, height)` in logical pixels, when it is not the one it has.
    pub bar: Option<(f64, f64)>,
    /// How much room the frame takes above the window's content: the window's layout is told when it changes.
    pub inset: Option<f64>,
}

/// One window's frame: what its nodes were last written, so that a change writes only what differs.
#[derive(Debug, Default)]
pub struct FrameModel {
    placed: Option<Placed>,
    inset: Option<f64>,
}

/// What the nodes' places were last written for.
#[derive(Clone, Debug, PartialEq)]
struct Placed {
    width: f64,
    chrome: f64,
    fullscreen: bool,
    sized: bool,
    reach: f64,
}

impl FrameModel {
    pub fn new() -> Self {
        Self::default()
    }

    /// The frame brought up to date for `facts`: the writes that differ from what it last had, the size of the bar, and the room
    /// it takes.
    pub fn update(&mut self, facts: &Facts) -> Update {
        let mut update = Update::default();
        let now = Placed {
            width: facts.width,
            chrome: facts.chrome,
            fullscreen: facts.fullscreen,
            sized: facts.sized(),
            reach: facts.reach,
        };
        let before = self.placed.as_ref();
        if before.is_none_or(|before| before.width != now.width || before.chrome != now.chrome) {
            update.bar = Some((now.width, now.chrome));
        }
        let mut put = |part: Part, key: &'static str, value: Prop| {
            update.writes.push(Write { part, key, value });
        };
        if before.is_none_or(|before| before.fullscreen != now.fullscreen) {
            put(Part::Bar, "visible", Prop::Bool(!now.fullscreen));
        }
        // The bar's top is the chrome above the window's content. The root's layout may give the chrome after the bar was made (a root
        // made while the fonts warm waits for them), so the place is written whenever the chrome changes, not once from what was known
        // when the bar's node was made.
        if before.is_none_or(|before| before.chrome != now.chrome) {
            put(Part::Bar, "y", Prop::Num(-now.chrome));
        }
        // A handle keeps to the window's edges, so a resize writes nothing for it: the pins change with the chrome and the reach only.
        let pinned_again =
            before.is_none_or(|before| before.chrome != now.chrome || before.reach != now.reach);
        for (at, handle) in Handle::ALL.into_iter().enumerate() {
            if pinned_again {
                let pins = handle.pins(-now.chrome, now.reach);
                put(Part::Handle(at), "pin", Prop::Texts(pins.edges));
                put(Part::Handle(at), "pin_offset", Prop::List(pins.offset));
                for (index, key) in ["x", "y", "width", "height"].into_iter().enumerate() {
                    put(Part::Handle(at), key, Prop::Num(pins.own[index]));
                }
            }
            if before.is_none_or(|before| before.sized != now.sized) {
                put(Part::Handle(at), "visible", Prop::Bool(now.sized));
            }
        }
        self.placed = Some(now);
        let inset = if facts.fullscreen { 0.0 } else { facts.chrome };
        if self.inset != Some(inset) {
            self.inset = Some(inset);
            update.inset = Some(inset);
        }
        update
    }
}
