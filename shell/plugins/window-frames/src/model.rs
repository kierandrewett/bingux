//! What a window's frame is, as numbers: where each node sits for the window's size and state, which properties a change writes,
//! and which pictures it wants. No tree is touched here, so the plugin's choices are tested without a compositor.
//!
//! A resize paints nothing: the bar's fill is one pixel wide and the compositor stretches it over the bar, the title is a picture
//! as wide as the title, and the buttons keep theirs. Only places are written. A title wider than the room left for it is drawn at
//! the width it shows, once for each width.

use bingux_ui::shell::{FrameButton, FrameButtonState, FrameLayout, FrameMetrics, FramePart};

/// The nodes of a frame that have a place or a picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Part {
    /// The bar: its picture is the fill, stretched over it, and its `label` is the window's title.
    Bar,
    /// The title, on the bar.
    Title,
    /// A window button, on the bar, in the order of [`FrameButton::ALL`].
    Button(usize),
    /// One of the eight resize handles, in the order of [`Handle::ALL`].
    Handle(usize),
}

/// A value written to a property of a node.
#[derive(Clone, Debug, PartialEq)]
pub enum Prop {
    Num(f64),
    Bool(bool),
    Text(String),
    Texts(Vec<String>),
}

/// One property of one node to write.
#[derive(Clone, Debug, PartialEq)]
pub struct Write {
    pub part: Part,
    pub key: &'static str,
    pub value: Prop,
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

/// Where the pointer is on the window buttons of a frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Pointer {
    #[default]
    Away,
    Over(FrameButton),
    Held(FrameButton),
}

impl Pointer {
    /// How the pointer is on `button`.
    pub fn on(self, button: FrameButton) -> FrameButtonState {
        match self {
            Pointer::Over(at) if at == button => FrameButtonState::Hovered,
            Pointer::Held(at) if at == button => FrameButtonState::Pressed,
            _ => FrameButtonState::Rest,
        }
    }
}

/// What a window is, as its frame follows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Facts {
    pub title: String,
    pub width: f64,
    pub height: f64,
    pub focused: bool,
    pub maximised: bool,
    pub fullscreen: bool,
    pub tiled: bool,
    /// The output's scale under the frame: at least 1.
    pub scale: f64,
    /// How far the handles reach outside the window (`resize-reach`).
    pub reach: f64,
}

impl Facts {
    /// Neither fullscreen, maximised nor tiled: the handles resize it.
    pub fn sized(&self) -> bool {
        !self.fullscreen && !self.maximised && !self.tiled
    }
}

/// The picture a node shows, or is to show: the part, its size in logical pixels and the scale.
#[derive(Clone, Debug, PartialEq)]
pub struct Want {
    pub part: FramePart,
    pub size: (f32, f32),
    pub scale: f64,
}

/// What a change of the window asks of its frame.
#[derive(Debug, Default, PartialEq)]
pub struct Update {
    /// The properties to write, in order.
    pub writes: Vec<Write>,
    /// The pictures to put on nodes, where they are not shown already.
    pub pictures: Vec<(Part, Want)>,
    /// How much room the frame takes above the window's content: the window's layout is told when it changes.
    pub inset: Option<f64>,
}

/// One window's frame: what its nodes were last written and shown, so that a change writes only what differs.
#[derive(Debug, Default)]
pub struct FrameModel {
    pointer: Pointer,
    placed: Option<Placed>,
    label: Option<String>,
    shown: Shown,
    /// The title the width was measured for, and how wide all of it is.
    natural: Option<(String, f32)>,
    inset: Option<f64>,
}

/// What the nodes' places were last written for.
#[derive(Clone, Debug, PartialEq)]
struct Placed {
    layout: FrameLayout,
    height: f64,
    fullscreen: bool,
    sized: bool,
    reach: f64,
}

/// The picture each node shows.
#[derive(Debug, Default)]
struct Shown {
    bar: Option<Want>,
    title: Option<Want>,
    buttons: [Option<Want>; 3],
}

impl FrameModel {
    pub fn new() -> Self {
        Self::default()
    }

    /// Where the pointer is on the buttons.
    pub fn pointer(&self) -> Pointer {
        self.pointer
    }

    /// The pointer moved on the buttons: whether that changes a picture.
    pub fn set_pointer(&mut self, pointer: Pointer) -> bool {
        std::mem::replace(&mut self.pointer, pointer) != pointer
    }

    /// Forgets what the nodes show, so that the next update puts every picture on again (the look changed).
    pub fn forget_pictures(&mut self) {
        self.shown = Shown::default();
    }

    /// The frame brought up to date for `facts`: the writes and pictures that differ from what it last had, and the room it takes.
    /// `measure` gives how wide a title is on one line.
    pub fn update(
        &mut self,
        facts: &Facts,
        metrics: &FrameMetrics,
        measure: impl FnOnce(&str) -> f32,
    ) -> Update {
        let mut update = Update::default();
        let natural = match &self.natural {
            Some((title, width)) if *title == facts.title => *width,
            _ => {
                let width = measure(&facts.title);
                self.natural = Some((facts.title.clone(), width));
                width
            }
        };
        let layout = metrics.layout(facts.width as f32, natural);
        let now = Placed {
            layout,
            height: facts.height,
            fullscreen: facts.fullscreen,
            sized: facts.sized(),
            reach: facts.reach,
        };
        self.write_places(&now, metrics, &mut update.writes);
        self.placed = Some(now);
        if self.label.as_deref() != Some(facts.title.as_str()) {
            update.writes.push(Write {
                part: Part::Bar,
                key: "label",
                value: Prop::Text(facts.title.clone()),
            });
            self.label = Some(facts.title.clone());
        }
        self.pictures(facts, &layout, metrics, &mut update);
        let inset = if facts.fullscreen {
            0.0
        } else {
            f64::from(metrics.height())
        };
        if self.inset != Some(inset) {
            self.inset = Some(inset);
            update.inset = Some(inset);
        }
        update
    }

    fn pictures(
        &mut self,
        facts: &Facts,
        layout: &FrameLayout,
        metrics: &FrameMetrics,
        update: &mut Update,
    ) {
        let fill = Want {
            part: FramePart::Fill,
            size: (1.0, metrics.height()),
            scale: facts.scale,
        };
        if self.shown.bar.as_ref() != Some(&fill) {
            self.shown.bar = Some(fill.clone());
            update.pictures.push((Part::Bar, fill));
        }
        let title = layout.title.map(|(_, width)| Want {
            part: FramePart::Title {
                text: facts.title.clone(),
                active: facts.focused,
            },
            size: (width, metrics.bar),
            scale: facts.scale,
        });
        if self.shown.title != title {
            self.shown.title.clone_from(&title);
            if let Some(title) = title {
                update.pictures.push((Part::Title, title));
            }
        }
        for (at, button) in FrameButton::ALL.into_iter().enumerate() {
            let want = Want {
                part: FramePart::Button {
                    button,
                    // Only the maximise button has a restore look: a maximise draws that one picture again.
                    maximised: facts.maximised && button == FrameButton::Maximise,
                    active: facts.focused,
                    state: self.pointer.on(button),
                },
                size: (metrics.target, metrics.target),
                scale: facts.scale,
            };
            if self.shown.buttons[at].as_ref() != Some(&want) {
                self.shown.buttons[at] = Some(want.clone());
                // What the picture shows is also state a test or a screen reader reads: the glyph's name and the pointer.
                update.writes.push(Write {
                    part: Part::Button(at),
                    key: "label",
                    value: Prop::Text(button.icon_name(facts.maximised).to_owned()),
                });
                let tags = match self.pointer.on(button) {
                    FrameButtonState::Rest => Vec::new(),
                    FrameButtonState::Hovered => vec!["hover".to_owned()],
                    FrameButtonState::Pressed => vec!["hover".to_owned(), "pressed".to_owned()],
                };
                update.writes.push(Write {
                    part: Part::Button(at),
                    key: "tags",
                    value: Prop::Texts(tags),
                });
                update.pictures.push((Part::Button(at), want));
            }
        }
    }

    /// Writes the places of the nodes that differ between what they were last written for and `now`.
    fn write_places(&self, now: &Placed, metrics: &FrameMetrics, writes: &mut Vec<Write>) {
        let before = self.placed.as_ref();
        let mut put =
            |part: Part, key: &'static str, value: Prop| writes.push(Write { part, key, value });
        let frame = f64::from(metrics.height());
        if before.is_none() {
            // What never changes with the window's size is written once.
            put(Part::Bar, "placement", Prop::Text("frame".to_owned()));
            put(Part::Bar, "x", Prop::Num(0.0));
            put(Part::Bar, "y", Prop::Num(-frame));
            put(Part::Bar, "height", Prop::Num(frame));
            put(Part::Title, "input", Prop::Bool(false));
            put(Part::Title, "y", Prop::Num(0.0));
            put(Part::Title, "height", Prop::Num(f64::from(metrics.bar)));
            for at in 0..3 {
                put(
                    Part::Button(at),
                    "width",
                    Prop::Num(f64::from(metrics.target)),
                );
                put(
                    Part::Button(at),
                    "height",
                    Prop::Num(f64::from(metrics.target)),
                );
            }
        }
        if before.is_none_or(|before| before.layout.width != now.layout.width) {
            put(Part::Bar, "width", Prop::Num(f64::from(now.layout.width)));
        }
        if before.is_none_or(|before| before.fullscreen != now.fullscreen) {
            put(Part::Bar, "visible", Prop::Bool(!now.fullscreen));
        }
        let title_was = before.map(|before| before.layout.title);
        if title_was != Some(now.layout.title) {
            match now.layout.title {
                Some((x, width)) => {
                    if title_was.flatten().is_none_or(|(was, _)| was != x) {
                        put(Part::Title, "x", Prop::Num(f64::from(x)));
                    }
                    if title_was.flatten().is_none_or(|(_, was)| was != width) {
                        put(Part::Title, "width", Prop::Num(f64::from(width)));
                    }
                    if title_was.flatten().is_none() {
                        put(Part::Title, "visible", Prop::Bool(true));
                    }
                }
                None => put(Part::Title, "visible", Prop::Bool(false)),
            }
        }
        for (at, (x, y)) in now.layout.buttons.iter().enumerate() {
            let was = before.map(|before| before.layout.buttons[at]);
            if was.is_none_or(|(was, _)| was != *x) {
                put(Part::Button(at), "x", Prop::Num(f64::from(*x)));
            }
            if was.is_none_or(|(_, was)| was != *y) {
                put(Part::Button(at), "y", Prop::Num(f64::from(*y)));
            }
        }
        for (at, handle) in Handle::ALL.into_iter().enumerate() {
            let rect = handle.rect(now.layout.width.into(), now.height, -frame, now.reach);
            let was = before.map(|before| {
                handle.rect(
                    before.layout.width.into(),
                    before.height,
                    -frame,
                    before.reach,
                )
            });
            for (index, key) in ["x", "y", "width", "height"].into_iter().enumerate() {
                if was.is_none_or(|was| was[index] != rect[index]) {
                    put(Part::Handle(at), key, Prop::Num(rect[index]));
                }
            }
            if before.is_none_or(|before| before.sized != now.sized) {
                put(Part::Handle(at), "visible", Prop::Bool(now.sized));
            }
        }
    }
}
