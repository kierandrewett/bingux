//! A [`Stage`] over Gnoblin's test compositor, and a harness that runs a [`Shell`] on it with a clock of its own.
//!
//! The compositor is `gnoblin_testkit::FakeCompositor`: it applies the compositor's real write rules (a property the schema
//! does not know, a value of the wrong kind or a reference to no node is refused with a panic that names it), so what the
//! shell writes is checked against the schema, not against what the test author remembers of it.
//!
//! `reserve` is the one operation the tree does not carry: `desks.reserve` is a method of the std object model, which the
//! fake has no part of. The fake writes the screen's `reserve` list as the std library does when it sums the plugins' shares,
//! and the session test reads the real `reserved` list from a running compositor.

#![allow(dead_code, clippy::type_complexity)]

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use bingux_shell_host::Shell;
use bingux_shell_host::stage::{
    Event, Fx, GrabId, GrabScope, Level, Nid, NodeEvent, OutputInfo, Picture, Result, Stage,
    StageError, Timed, Val,
};
use gnoblin_testkit::compositor::{FakeCompositor, ROOT};
use gnoblin_tree_client::session::{NodeEvent as Changed, TreeSession};
use gnoblin_tree_client::tree_mirror::{MirrorValue, TreeIncoming, TxAnimation};

pub const SEAT: u64 = 21;

/// `BUFFER_MAGIC`: the bytes `GBUF`, little-endian.
const MAGIC: u32 = u32::from_le_bytes(*b"GBUF");

/// What the compositor was told about a node's picture, decoded from the wire bytes the shell sent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Written {
    pub width: u32,
    pub height: u32,
    pub damage: Vec<[u32; 4]>,
}

pub struct Fake {
    pub comp: FakeCompositor,
    session: TreeSession,
    pending: Vec<Event>,
    pub logs: Rc<RefCell<Vec<(Level, String)>>>,
    next_claim: i64,
    reserves: BTreeMap<u64, [u32; 4]>,
    /// The nodes the shell made that have not been reported gone.
    made: BTreeSet<u64>,
    /// Whether the stage tells the shell that a node left the tree. A stage that does not still refuses writes to the node.
    tells_gone: bool,
    /// The tokens of `when_answered` that the compositor has not answered yet.
    awaiting: Vec<u64>,
    /// How many of the next pictures the compositor refuses, not counting a click catcher's single pixel (a test of a card whose
    /// picture is owed).
    pub refuse_pixels: usize,
    /// Whether the compositor refuses every timed write (a test of a motion that cannot be played).
    pub refuse_timed: bool,
}

fn value(value: Val) -> MirrorValue {
    match value {
        Val::Bool(value) => MirrorValue::Bool(value),
        Val::Num(value) => MirrorValue::Double(value),
        Val::Text(value) => MirrorValue::Text(value),
        Val::Node(value) => MirrorValue::Node(value.0),
        Val::List(value) => MirrorValue::List(value),
        Val::Texts(value) => MirrorValue::Texts(value),
    }
}

fn refused(what: &str, error: impl std::fmt::Debug) -> StageError {
    StageError::new(format!("{what}: {error:?}"))
}

/// The effect kinds a GLES or Vulkan renderer lists, and the software renderer's.
pub const GPU_KINDS: [&str; 6] = [
    "shadow",
    "inset-shadow",
    "border",
    "background",
    "filter",
    "program",
];
pub const SOFTWARE_KINDS: [&str; 6] = [
    "blur",
    "shadow",
    "inset-shadow",
    "border",
    "background",
    "filter",
];

impl Fake {
    /// A compositor with one seat, these outputs (`(id, connector, (x, y, width, height), scale)`) and a renderer that draws
    /// `kinds` of effect. The seat and the outputs are in the tree before the session attaches, as they are at boot.
    pub fn new(outputs: &[(u64, &str, (f64, f64, f64, f64), f64)], kinds: &[&str]) -> Self {
        let comp = FakeCompositor::new();
        comp.add_node(
            SEAT,
            ROOT,
            "seat",
            vec![("name", MirrorValue::Text("seat0".to_owned()))],
        );
        for (index, (id, name, rect, scale)) in outputs.iter().enumerate() {
            comp.add_screen(*id, name, *rect, index == 0);
            // No supersampling here: both scales are the one given.
            comp.preset(*id, "output_scale", MirrorValue::Double(*scale));
            comp.preset(*id, "effective_scale", MirrorValue::Double(*scale));
        }
        comp.preset(
            SEAT,
            "effect_kinds",
            MirrorValue::Texts(kinds.iter().map(|kind| (*kind).to_owned()).collect()),
        );
        Self::over(comp)
    }

    /// A stage over a compositor the test has built.
    pub fn over(comp: FakeCompositor) -> Self {
        let session = TreeSession::attach(Box::new(comp.clone()), Duration::from_secs(2))
            .expect("the session attaches");
        Self {
            comp,
            session,
            pending: Vec::new(),
            logs: Rc::new(RefCell::new(Vec::new())),
            next_claim: 1,
            reserves: BTreeMap::new(),
            made: BTreeSet::new(),
            tells_gone: true,
            awaiting: Vec::new(),
            refuse_pixels: 0,
            refuse_timed: false,
        }
    }

    /// Sends what the shell wrote and reads what came back, until the two have settled.
    pub fn sync(&mut self) {
        for _ in 0..8 {
            let sent = self.session.flush().expect("a flush");
            let pumped = self.session.pump().expect("a pump");
            let quiet = pumped.is_empty() && !sent;
            if self.session.is_settled() {
                for token in self.awaiting.drain(..) {
                    self.pending.push(Event::Answered(token));
                }
            }
            for change in &pumped.changes {
                match change {
                    Changed::Created { class, .. } | Changed::Destroyed { class, .. }
                        if class == "screen" =>
                    {
                        self.pending.push(Event::Outputs);
                    }
                    Changed::Changed {
                        class, key, node, ..
                    } if class == "screen" && key != "reserve" && key != "reserved" => {
                        let _ = node;
                        self.pending.push(Event::Outputs);
                    }
                    Changed::Changed {
                        class, key, node, ..
                    } if class == "buffer" && key == "buffer_scale" => {
                        self.pending.push(Event::BufferScale(Nid(*node)));
                    }
                    Changed::Destroyed { node, removed, .. } if self.tells_gone => {
                        // One report per node that left, the deepest first, as the compositor's destruction callback gives them.
                        let left = removed
                            .iter()
                            .map(|(id, _)| id)
                            .chain(std::iter::once(node));
                        for gone in left {
                            if self.made.contains(gone) {
                                self.pending.push(Event::NodeGone(Nid(*gone)));
                            }
                        }
                    }
                    _ => {}
                }
            }
            for incoming in pumped.incoming {
                match incoming {
                    TreeIncoming::Event(event) => self.pending.push(Event::Node(NodeEvent {
                        node: Nid(event.node),
                        kind: event.kind,
                        x: event.fields.x,
                        y: event.fields.y,
                        button: event.fields.button,
                        key: event.fields.key,
                        text: event.fields.text,
                        dx: event.fields.dx,
                        dy: event.fields.dy,
                        pressed: event.fields.pressed,
                    })),
                    TreeIncoming::TrackEnded {
                        node,
                        property,
                        completed,
                        ..
                    } => {
                        self.pending.push(Event::TrackEnded {
                            node: Nid(node),
                            property,
                            completed,
                        });
                    }
                    _ => {}
                }
            }
            if quiet {
                break;
            }
        }
    }

    pub fn get(&self, node: Nid, key: &str) -> Option<MirrorValue> {
        self.comp.value(node.0, key)
    }

    pub fn number(&self, node: Nid, key: &str) -> f64 {
        self.comp.number(node.0, key)
    }

    /// The picture the compositor last took for a node, as the wire bytes say.
    pub fn picture(&self, node: Nid) -> Option<Written> {
        let Some(MirrorValue::Bytes(bytes)) = self.get(node, "pixels") else {
            return None;
        };
        let word = |at: usize| {
            u32::from_le_bytes(bytes[at * 4..at * 4 + 4].try_into().expect("four bytes"))
        };
        assert_eq!(word(0), MAGIC, "the picture starts with GBUF");
        let count = word(3) as usize;
        let damage = (0..count)
            .map(|i| {
                [
                    word(4 + i * 4),
                    word(5 + i * 4),
                    word(6 + i * 4),
                    word(7 + i * 4),
                ]
            })
            .collect();
        Some(Written {
            width: word(1),
            height: word(2),
            damage,
        })
    }

    /// How many times the shell wrote a picture to `node` (counted over what the compositor was sent).
    pub fn picture_writes(&self, node: Nid) -> usize {
        self.comp
            .ops()
            .into_iter()
            .filter(|op| matches!(op, gnoblin_tree_client::tree_mirror::TxOp::Set { node: n, key, .. } if *n == node.0 && key == "pixels"))
            .count()
    }

    /// The damage of each picture the shell wrote to `node`, oldest first, as `[x, y, width, height]` in pixels; a write with no
    /// rectangle repainted the whole picture.
    pub fn picture_damage(&self, node: Nid) -> Vec<Vec<[u32; 4]>> {
        self.comp
            .ops()
            .into_iter()
            .filter_map(|op| match op {
                gnoblin_tree_client::tree_mirror::TxOp::Set {
                    node: n,
                    key,
                    value: MirrorValue::Bytes(bytes),
                    ..
                } if n == node.0 && key == "pixels" => Some(bytes),
                _ => None,
            })
            .map(|bytes| {
                let word = |at: usize| {
                    u32::from_le_bytes(bytes[at * 4..at * 4 + 4].try_into().expect("four bytes"))
                };
                (0..word(3) as usize)
                    .map(|rect| {
                        let first = 4 + rect * 4;
                        [
                            word(first),
                            word(first + 1),
                            word(first + 2),
                            word(first + 3),
                        ]
                    })
                    .collect()
            })
            .collect()
    }

    /// Every write of any `pixels` since the last [`FakeCompositor::clear_sent`].
    pub fn any_picture_writes(&self) -> usize {
        self.comp
            .ops()
            .into_iter()
            .filter(|op| matches!(op, gnoblin_tree_client::tree_mirror::TxOp::Set { key, .. } if key == "pixels"))
            .count()
    }

    pub fn log_lines(&self) -> Vec<String> {
        self.logs
            .borrow()
            .iter()
            .map(|(_, line)| line.clone())
            .collect()
    }

    /// Makes the stage stop telling the shell that nodes left the tree (it still refuses writes to them as `no such node`).
    pub fn stop_telling_gone(&mut self) {
        self.tells_gone = false;
    }

    /// Settles the answer of a call about `nodes`: a refusal is the node's own when the mirror no longer holds one of them, and
    /// then it is told as gone, and the node is queued as gone, as the Gnoblin stage does.
    fn settle<T>(&mut self, nodes: &[Nid], result: Result<T>) -> Result<T> {
        let Err(error) = &result else {
            return result;
        };
        let mut gone = false;
        for node in nodes {
            if self.session.class_of(node.0).is_none() {
                gone = true;
                if self.tells_gone && self.made.contains(&node.0) {
                    self.pending.push(Event::NodeGone(*node));
                }
            }
        }
        if gone {
            Err(StageError::gone(error.to_string()))
        } else {
            result
        }
    }

    pub fn reserved(&self, output: u64) -> [u32; 4] {
        self.reserves.get(&output).copied().unwrap_or([0; 4])
    }
}

impl Stage for Fake {
    fn outputs(&mut self) -> Result<Vec<OutputInfo>> {
        let children = self
            .session
            .children_of(self.session.root())
            .map(<[u64]>::to_vec)
            .unwrap_or_default();
        let mut outputs = Vec::new();
        for id in children {
            if self.session.class_of(id).as_deref() != Some("screen") {
                continue;
            }
            let num = |key: &str, default: f64| match self.session.get(id, key) {
                Some(MirrorValue::Double(value)) => *value,
                _ => default,
            };
            outputs.push(OutputInfo {
                id: Nid(id),
                connector: match self.session.get(id, "name") {
                    Some(MirrorValue::Text(name)) => name.clone(),
                    _ => String::new(),
                },
                x: num("x", 0.0),
                y: num("y", 0.0),
                width: num("width", 0.0),
                height: num("height", 0.0),
                scale: num("effective_scale", 1.0),
                enabled: !matches!(
                    self.session.get(id, "enabled"),
                    Some(MirrorValue::Bool(false))
                ),
                primary: matches!(
                    self.session.get(id, "primary"),
                    Some(MirrorValue::Bool(true))
                ),
            });
        }
        Ok(outputs)
    }

    fn create_buffer(&mut self, name: &str) -> Result<Nid> {
        let id = self
            .session
            .create("buffer")
            .map_err(|e| refused("create", e))?;
        self.made.insert(id);
        self.session
            .set(
                id,
                "name",
                MirrorValue::Text(name.to_owned()),
                TxAnimation::default(),
            )
            .map_err(|e| refused("name", e))?;
        Ok(Nid(id))
    }

    fn create_group(&mut self, name: &str) -> Result<Nid> {
        let id = self
            .session
            .create("node")
            .map_err(|e| refused("create", e))?;
        self.made.insert(id);
        self.session
            .set(
                id,
                "name",
                MirrorValue::Text(name.to_owned()),
                TxAnimation::default(),
            )
            .map_err(|e| refused("name", e))?;
        Ok(Nid(id))
    }

    fn create_view(&mut self, name: &str) -> Result<Nid> {
        let id = self
            .session
            .create("view")
            .map_err(|e| refused("create", e))?;
        self.made.insert(id);
        self.session
            .set(
                id,
                "name",
                MirrorValue::Text(name.to_owned()),
                TxAnimation::default(),
            )
            .map_err(|e| refused("name", e))?;
        Ok(Nid(id))
    }

    fn insert_top(&mut self, node: Nid) -> Result<()> {
        let root = self.session.root();
        let result = self
            .session
            .insert(node.0, root, -1)
            .map_err(|e| refused("insert", e));
        self.settle(&[node], result)
    }

    fn insert_into(&mut self, node: Nid, parent: Nid) -> Result<()> {
        let result = self
            .session
            .insert(node.0, parent.0, -1)
            .map_err(|e| refused("insert", e));
        self.settle(&[node, parent], result)
    }

    fn destroy(&mut self, node: Nid) -> Result<()> {
        self.made.remove(&node.0);
        if self.session.class_of(node.0).is_none() {
            return Ok(());
        }
        self.session
            .destroy(node.0)
            .map(|_| ())
            .map_err(|e| refused("destroy", e))
    }

    fn set(&mut self, node: Nid, property: &str, val: Val) -> Result<()> {
        let result = self
            .session
            .set(node.0, property, value(val), TxAnimation::default())
            .map_err(|e| refused(property, e));
        self.settle(&[node], result)
    }

    fn get_num(&mut self, node: Nid, property: &str) -> Option<f64> {
        match self.session.get(node.0, property) {
            Some(MirrorValue::Double(value)) => Some(*value),
            _ => None,
        }
    }

    fn set_timed(&mut self, node: Nid, property: &str, to: f64, timing: &Timed) -> Result<()> {
        if self.refuse_timed {
            return Err(refused(property, "a timed write the test refuses"));
        }
        let animation = TxAnimation {
            seconds: Some(timing.seconds),
            delay: Some(timing.delay),
            tween: None,
            samples: Some(timing.samples.clone()),
        };
        let result = self
            .session
            .set(node.0, property, MirrorValue::Double(to), animation)
            .map_err(|e| refused(property, e));
        self.settle(&[node], result)
    }

    fn set_timed_list(
        &mut self,
        node: Nid,
        property: &str,
        to: &[f64],
        timing: &Timed,
    ) -> Result<()> {
        if self.refuse_timed {
            return Err(refused(property, "a timed write the test refuses"));
        }
        let animation = TxAnimation {
            seconds: Some(timing.seconds),
            delay: Some(timing.delay),
            tween: None,
            samples: Some(timing.samples.clone()),
        };
        let result = self
            .session
            .set(node.0, property, MirrorValue::List(to.to_vec()), animation)
            .map_err(|e| refused(property, e));
        self.settle(&[node], result)
    }

    fn set_effects(&mut self, node: Nid, effects: &[Fx]) -> Result<()> {
        let list = effects.iter().map(effect_properties).collect();
        let result = self
            .session
            .set(
                node.0,
                "effects",
                MirrorValue::Effects(list),
                TxAnimation::default(),
            )
            .map_err(|e| refused("effects", e));
        self.settle(&[node], result)
    }

    fn set_pixels(&mut self, node: Nid, picture: &Picture<'_>) -> Result<()> {
        if self.refuse_pixels > 0 && picture.width > 1 {
            self.refuse_pixels -= 1;
            return Err(refused("pixels", "a picture the test refuses"));
        }
        let mut bytes = Vec::with_capacity(16 + picture.damage.len() * 16 + picture.rows.len());
        let header = [
            MAGIC,
            picture.width,
            picture.height,
            picture.damage.len() as u32,
        ];
        for word in header.iter().chain(picture.damage.iter().flatten()) {
            bytes.extend_from_slice(&word.to_le_bytes());
        }
        bytes.extend_from_slice(picture.rows);
        let result = self
            .session
            .set(
                node.0,
                "pixels",
                MirrorValue::Bytes(Arc::from(bytes)),
                TxAnimation::default(),
            )
            .map_err(|e| refused("pixels", e));
        self.settle(&[node], result)
    }

    fn effect_kinds(&mut self) -> Vec<String> {
        match self.session.get(SEAT, "effect_kinds") {
            Some(MirrorValue::Texts(kinds)) => kinds.clone(),
            _ => Vec::new(),
        }
    }

    fn reduced_motion(&mut self) -> bool {
        matches!(
            self.session.get(SEAT, "reduced_motion"),
            Some(MirrorValue::Bool(true))
        )
    }

    fn focus(&mut self) -> Option<Nid> {
        match self.session.get(SEAT, "focus") {
            Some(MirrorValue::Node(id)) if *id != 0 => Some(Nid(*id)),
            _ => None,
        }
    }

    fn set_focus(&mut self, node: Option<Nid>) -> Result<()> {
        self.session
            .set(
                SEAT,
                "focus",
                MirrorValue::Node(node.map_or(0, |node| node.0)),
                TxAnimation::default(),
            )
            .map_err(|e| refused("focus", e))
    }

    fn when_answered(&mut self, token: u64) -> Result<()> {
        self.awaiting.push(token);
        Ok(())
    }

    fn grab(&mut self, node: Nid, scope: GrabScope) -> Result<GrabId> {
        let id = self.next_claim;
        self.next_claim += 1;
        let mut args = id.to_le_bytes().to_vec();
        args.extend_from_slice(&i64::try_from(node.0).expect("a node id").to_le_bytes());
        let scope = match scope {
            GrabScope::Keyboard => "keyboard",
            GrabScope::Pointer => "pointer",
            GrabScope::Both => "both",
        };
        self.session
            .call(SEAT, "grab", args, scope.to_owned())
            .map_err(|e| refused("grab", e))?;
        Ok(GrabId(id as u64))
    }

    fn release(&mut self, grab: GrabId) {
        let _ = self.session.call(
            SEAT,
            "unclaim",
            (grab.0 as i64).to_le_bytes().to_vec(),
            String::new(),
        );
    }

    fn set_cursor(&mut self, shape: &str) -> Result<()> {
        self.session
            .set(
                SEAT,
                "cursor_shape",
                MirrorValue::Text(shape.to_owned()),
                TxAnimation::default(),
            )
            .map_err(|e| refused("cursor", e))
    }

    fn reserve(&mut self, output: Nid, insets: [u32; 4]) -> Result<()> {
        self.reserves.insert(output.0, insets);
        let list = insets.map(f64::from).to_vec();
        self.session
            .set(
                output.0,
                "reserve",
                MirrorValue::List(list),
                TxAnimation::default(),
            )
            .map_err(|e| refused("reserve", e))
    }

    fn take_events(&mut self) -> Vec<Event> {
        let mut events = std::mem::take(&mut self.pending);
        // A node is reported once.
        events.retain(|event| match event {
            Event::NodeGone(node) => self.made.remove(&node.0),
            _ => true,
        });
        events
    }

    fn log(&mut self, level: Level, message: &str) {
        self.logs.borrow_mut().push((level, message.to_owned()));
    }
}

fn effect_properties(fx: &Fx) -> gnoblin_tree_client::tree_mirror::effect::Properties {
    use gnoblin_tree_client::tree_mirror::effect::Properties;
    match fx {
        Fx::Shadow {
            offset_x,
            offset_y,
            blur,
            spread,
            colour,
            inset,
        } => Properties {
            kind: "shadow".to_owned(),
            offset_x: *offset_x,
            offset_y: *offset_y,
            blur_radius: *blur,
            spread: *spread,
            colour: colour.hex(),
            inset: *inset,
            ..Properties::default()
        },
        Fx::Border {
            width,
            offset,
            colour,
            inset,
        } => Properties {
            kind: "border".to_owned(),
            width: *width,
            offset: *offset,
            colour: colour.hex(),
            inset: *inset,
            ..Properties::default()
        },
        Fx::Background { colour } => Properties {
            kind: "background".to_owned(),
            colour: colour.hex(),
            ..Properties::default()
        },
        Fx::Blur(plan) => Properties {
            kind: "program".to_owned(),
            pad: plan.pad,
            program: plan
                .passes
                .iter()
                .map(|pass| gnoblin_proto::tree::effect_pass::Properties {
                    source: pass.source.clone(),
                    first: pass.first.spelling(),
                    downscale: u64::from(pass.downscale),
                    params: pass.params.clone(),
                    ..Default::default()
                })
                .collect(),
            ..Properties::default()
        },
    }
}

/// The clock's step in [`Rig::until`]: one frame at 60 Hz.
const TURN: Duration = Duration::from_millis(16);

/// A shell on a fake compositor, with a clock the test moves by hand.
pub struct Rig {
    pub shell: Shell<Fake>,
    pub comp: FakeCompositor,
    pub logs: Rc<RefCell<Vec<(Level, String)>>>,
    pub now: Instant,
}

impl Rig {
    /// A shell over `outputs`. Nothing is on it yet: add surfaces, then [`Rig::start`].
    pub fn new(outputs: &[(u64, &str, (f64, f64, f64, f64), f64)]) -> Self {
        Self::with_kinds(outputs, &GPU_KINDS)
    }

    /// As [`Rig::new`], on a renderer that draws only `kinds` of effect.
    pub fn with_kinds(outputs: &[(u64, &str, (f64, f64, f64, f64), f64)], kinds: &[&str]) -> Self {
        let stage = Fake::new(outputs, kinds);
        let comp = stage.comp.clone();
        let logs = Rc::clone(&stage.logs);
        let mut shell = Shell::new(stage);
        // The fake compositor and the test contents are slower than a plugin's own, and the tests run on busy machines: the
        // budgets are for the tests of the budget (`a_turn_that_spends_more_cpu_than_its_budget...`), which set their own.
        shell.set_turn_budget(Duration::from_secs(60));
        shell.set_write_budget(1.0e6);
        Self {
            shell,
            comp,
            logs,
            now: Instant::now(),
        }
    }

    /// Starts the shell and takes the turns that make its surfaces and first pictures (the plugin host's own loop takes them after
    /// the entry returns).
    pub fn start(&mut self) {
        self.shell.start(self.now);
        self.shell.stage().sync();
        for _ in 0..4 {
            self.turn();
        }
    }

    /// Moves the clock by `by`, takes a turn and lets the compositor answer.
    pub fn advance(&mut self, by: Duration) {
        self.now += by;
        self.turn();
    }

    /// Takes a turn at the current time and lets the compositor answer, twice: what a turn writes can raise events.
    pub fn turn(&mut self) {
        for _ in 0..2 {
            self.shell.stage().sync();
            self.shell.pump(self.now);
            self.shell.stage().sync();
        }
    }

    /// Takes turns until `done` holds, and answers whether it did within `within` of the clock: for what a user waits for (a card to
    /// come up), not for what the test counts.
    ///
    /// A root paces its frames on the machine's own clock (`EmbedRoot::next_frame_due`), which the clock this rig moves by hand is
    /// not: when the machine runs ahead of it (a busy one, a debug build making its first root) the root is not due again for as
    /// many of the rig's turns as the machine ran ahead, so a fixed count of turns finds the card up on a quiet machine and not on
    /// a busy one. Each turn here moves the clock a frame, or to the machine's own time when that is later: the clock never stays
    /// behind the machine's, and a frame that is due on the machine is due here.
    pub fn until(&mut self, within: Duration, mut done: impl FnMut(&Self) -> bool) -> bool {
        let end = self.now + within;
        while !done(self) {
            if self.now >= end {
                return false;
            }
            self.now = (self.now + TURN).max(Instant::now());
            self.turn();
        }
        true
    }

    /// Takes a turn, then more, until the shell asks for no more (every frame a card wanted is painted, every animation it ran has
    /// ended), and answers whether that happened within `within` of real time. The first turn reads what the compositor has delivered
    /// and the shell has not yet seen, which is what the first answer depends on.
    ///
    /// A root's animations (a tween, a caret's fade) run on the machine's clock, not on the clock this rig moves by hand, so they
    /// end after enough real time however many turns were taken. Each later turn waits 2 ms of real time and moves the clock as
    /// [`Rig::until`] does.
    pub fn rest(&mut self, within: Duration) -> bool {
        let end = Instant::now() + within;
        self.turn();
        while self.shell.next_wake().is_some() {
            if Instant::now() >= end {
                return false;
            }
            std::thread::sleep(Duration::from_millis(2));
            self.now = (self.now + TURN).max(Instant::now());
            self.turn();
        }
        true
    }

    pub fn stage(&mut self) -> &mut Fake {
        self.shell.stage()
    }

    /// The only node of the tree named `name`.
    pub fn node(&self, name: &str) -> Nid {
        Nid(self
            .comp
            .named(name)
            .unwrap_or_else(|| panic!("no node named {name:?}")))
    }

    pub fn warnings(&self) -> Vec<String> {
        self.logs
            .borrow()
            .iter()
            .filter(|(level, _)| *level == Level::Warn)
            .map(|(_, line)| line.clone())
            .collect()
    }
}
