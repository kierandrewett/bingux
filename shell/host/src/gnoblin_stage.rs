//! [`Stage`] over the Gnoblin plugin SDK, for a native plugin.
//!
//! Callbacks the compositor makes (an output came, a node got input, a timed write ended) only queue an [`Event`] and call
//! the `wake` closure the plugin entry gives, which takes a turn of the shell. Nothing else in the host runs inside a
//! callback, so a panic in a content cannot happen while the SDK holds the dispatch.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gnoblin::stdlib::Desks;
use gnoblin::stdlib::prelude::*;
use gnoblin::tree::{
    Effect, EffectKind, Node, NodeId, Pixels, PluginValue, ProgramPass, Timing, Value,
};
use gnoblin::{CoreError, ErrorKind, Gnoblin, Host, LogLevel, Subscription};

use crate::stage::{
    Event, Fx, GrabId, GrabScope, Level, Nid, NodeEvent, OutputInfo, Picture, Result, Stage,
    StageError, Timed, Val,
};

/// The screen properties that change what a surface places or draws.
const SCREEN_PROPERTIES: [&str; 7] = [
    "x",
    "y",
    "width",
    "height",
    "output_scale",
    "enabled",
    "primary",
];

fn fail(context: &str, error: impl std::fmt::Display) -> StageError {
    StageError::new(format!("{context}: {error}"))
}

/// A refusal of a call on nodes: `no such node` says a node is gone, which [`GnoblinStage::checked`] settles to the nodes the call
/// was about (the error does not say which one, and a node a write refers to may be the one that is gone).
fn fail_on_nodes(context: &str, error: &CoreError) -> StageError {
    if error.kind() == ErrorKind::NoSuchNode {
        StageError::gone(format!("{context}: {error}"))
    } else {
        fail(context, error)
    }
}

fn nid(id: NodeId) -> Nid {
    Nid(id.0)
}

/// The tree of a running Gnoblin session.
pub struct GnoblinStage {
    g: Gnoblin,
    host: Host,
    events: Rc<RefCell<Vec<Event>>>,
    wake: Rc<dyn Fn()>,
    nodes: HashMap<Nid, (Node, Option<Subscription>)>,
    /// The ids of the nodes in `nodes` that have not been reported gone, which the compositor's destruction callback reads.
    ours: Rc<RefCell<HashSet<u64>>>,
    /// For each id, how many destruction callbacks the host asked for itself and has not heard yet. The compositor gives the ids
    /// of destroyed nodes to the nodes made next and tells of a destruction later, so a callback may come when the id is a new
    /// node's: it names the node the host destroyed, and is not a report that the new one left.
    silenced: Rc<RefCell<HashMap<u64, u32>>>,
    /// What names this plugin's nodes in the compositor, so that no other plugin's node has the same name.
    owner: String,
    grabs: HashMap<u64, Subscription>,
    next_grab: u64,
    seat: Option<Node>,
    desks: Option<Desks>,
    /// Whether the compositor refused a list with a shader pass in it, so no list is sent with one again.
    programs_refused: bool,
}

impl GnoblinStage {
    /// Writes a node's effects list, checked like every write.
    fn write_effects(&mut self, node: Nid, effects: &[Effect]) -> Result<()> {
        let result = self.node(node).and_then(|held| {
            held.set_effects(effects)
                .map_err(|e| fail_on_nodes("effects", &e))
        });
        self.checked(&[node], result)
    }

    /// Listens for outputs, buffer scales and the end of timed writes. `wake` runs after each one is queued.
    ///
    /// # Errors
    ///
    /// A subscription was refused.
    pub fn new(g: &Gnoblin, wake: Rc<dyn Fn()>) -> gnoblin::Result<Self> {
        let host = g.host().clone();
        let events: Rc<RefCell<Vec<Event>>> = Rc::new(RefCell::new(Vec::new()));
        let push = |event: Event, events: &Rc<RefCell<Vec<Event>>>, wake: &Rc<dyn Fn()>| {
            events.borrow_mut().push(event);
            wake();
        };
        {
            let (events, wake) = (Rc::clone(&events), Rc::clone(&wake));
            host.on_output_created(move |_, _| push(Event::Outputs, &events, &wake))?;
        }
        {
            let (events, wake) = (Rc::clone(&events), Rc::clone(&wake));
            host.on_output_destroyed(move |_, _| push(Event::Outputs, &events, &wake))?;
        }
        for property in SCREEN_PROPERTIES {
            let (events, wake) = (Rc::clone(&events), Rc::clone(&wake));
            host.on_class_property_changed("screen", property, move |_, _, _| {
                push(Event::Outputs, &events, &wake)
            })?;
        }
        {
            let (events, wake) = (Rc::clone(&events), Rc::clone(&wake));
            host.on_class_property_changed("buffer", "buffer_scale", move |_, node, _| {
                push(Event::BufferScale(nid(node.id())), &events, &wake);
            })?;
        }
        // A node of ours that leaves the tree without our asking (its parent went, the compositor removed it) is reported once.
        let ours: Rc<RefCell<HashSet<u64>>> = Rc::new(RefCell::new(HashSet::new()));
        let silenced: Rc<RefCell<HashMap<u64, u32>>> = Rc::new(RefCell::new(HashMap::new()));
        for class in ["buffer", "node", "view"] {
            let (events, wake, ours, silenced) = (
                Rc::clone(&events),
                Rc::clone(&wake),
                Rc::clone(&ours),
                Rc::clone(&silenced),
            );
            host.on_node_destroyed(class, move |_, node| {
                let id = node.id().0;
                {
                    let mut silenced = silenced.borrow_mut();
                    if let Some(heard) = silenced.get_mut(&id) {
                        // The host destroyed this one itself: this is its destruction, not the departure of a node made since.
                        *heard -= 1;
                        if *heard == 0 {
                            silenced.remove(&id);
                        }
                        return;
                    }
                }
                if ours.borrow().contains(&id) {
                    push(Event::NodeGone(nid(node.id())), &events, &wake);
                }
            })?;
        }
        {
            let (events, wake) = (Rc::clone(&events), Rc::clone(&wake));
            host.on_signal_named("tree", "track_ended", move |_, event| {
                let node = match event.value(0) {
                    Some(PluginValue::Uint(node)) => Nid(node),
                    _ => return,
                };
                let property = match event.value(1) {
                    Some(PluginValue::Text(text)) => text.to_owned(),
                    _ => return,
                };
                let completed = matches!(event.value(2), Some(PluginValue::Text("completed")));
                push(
                    Event::TrackEnded {
                        node,
                        property,
                        completed,
                    },
                    &events,
                    &wake,
                );
            })?;
        }
        let seat = host
            .root()
            .ok()
            .and_then(|root| root.children().ok())
            .and_then(|children| {
                children
                    .into_iter()
                    .find(|node| node.class_name().is_ok_and(|class| class == "seat"))
            });
        // The plugin's file name stands for it: the same across reloads, and no other plugin has it.
        let owner = host
            .info()
            .ok()
            .and_then(|info| {
                std::path::Path::new(&info.module_path)
                    .file_stem()
                    .map(|stem| stem.to_string_lossy().into_owned())
            })
            .unwrap_or_default();
        Ok(Self {
            g: g.clone(),
            host,
            events,
            wake,
            nodes: HashMap::new(),
            ours,
            silenced,
            owner,
            grabs: HashMap::new(),
            next_grab: 1,
            seat,
            desks: None,
            programs_refused: false,
        })
    }

    fn node(&self, node: Nid) -> Result<&Node> {
        self.nodes
            .get(&node)
            .map(|(node, _)| node)
            .ok_or_else(|| StageError::gone(format!("node {} is not in the tree", node.0)))
    }

    fn seat(&self) -> Result<&Node> {
        self.seat
            .as_ref()
            .ok_or_else(|| StageError::new("the tree has no seat"))
    }

    /// Settles the answer of a call that was about `nodes`: a `no such node` is the node's own only when the compositor does
    /// not hold the node. Each of ours that is gone is queued as an [`Event::NodeGone`] (once: [`Stage::take_events`] drops the
    /// repeats), and a refusal about a node that is still there (a write that names a window that closed) stays a plain one.
    fn checked<T>(&mut self, nodes: &[Nid], result: Result<T>) -> Result<T> {
        let Err(error) = &result else {
            return result;
        };
        if !error.is_gone() {
            return result;
        }
        let mut ours_gone = false;
        for &node in nodes {
            let alive = self
                .nodes
                .get(&node)
                .is_some_and(|(held, _)| held.class_name().is_ok());
            if !alive && self.ours.borrow_mut().remove(&node.0) {
                self.events.borrow_mut().push(Event::NodeGone(node));
            }
            ours_gone |= !alive;
        }
        if ours_gone {
            result
        } else {
            Err(StageError::new(error.to_string()))
        }
    }

    /// Makes a node of `class` for `name`. Gnoblin gives a plugin the node that already holds a name, whoever made it, so the name
    /// the compositor knows is scoped to this plugin: two plugins that both make a card, or the group cards sit in, get two nodes,
    /// and one's `destroy` cannot take the other's node away.
    fn make(&mut self, class: &str, name: &str, listen: bool) -> Result<Nid> {
        let scoped = if self.owner.is_empty() {
            name.to_owned()
        } else {
            format!("{}: {name}", self.owner)
        };
        let adopted = self
            .host
            .adopt_ephemeral_node(class, &scoped)
            .map_err(|e| fail(name, e))?;
        let node = adopted.node;
        let id = nid(node.id());
        let subscription = if listen {
            let (events, wake) = (Rc::clone(&self.events), Rc::clone(&self.wake));
            let subscription = self
                .host
                .on_node_event(&node, move |_, event| {
                    events.borrow_mut().push(Event::Node(NodeEvent {
                        node: nid(event.node),
                        kind: event.kind.clone(),
                        x: event.x,
                        y: event.y,
                        button: event.button,
                        key: event.key.clone(),
                        text: event.text.clone(),
                        dx: event.dx,
                        dy: event.dy,
                        pressed: event.pressed,
                    }));
                    wake();
                })
                .map_err(|e| fail(name, e))?;
            Some(subscription)
        } else {
            None
        };
        self.ours.borrow_mut().insert(id.0);
        self.nodes.insert(id, (node, subscription));
        Ok(id)
    }
}

fn effect(fx: &Fx) -> Effect {
    match fx {
        Fx::Shadow {
            offset_x,
            offset_y,
            blur,
            spread,
            colour,
            inset,
        } => Effect {
            offset_x: *offset_x,
            offset_y: *offset_y,
            blur_radius: *blur,
            spread: *spread,
            colour: colour.hex(),
            inset: *inset,
            ..Effect::new(EffectKind::Shadow)
        },
        Fx::Border {
            width,
            offset,
            colour,
            inset,
        } => Effect {
            width: *width,
            offset: *offset,
            colour: colour.hex(),
            inset: *inset,
            ..Effect::new(EffectKind::Border)
        },
        Fx::Background { colour } => Effect {
            colour: colour.hex(),
            ..Effect::new(EffectKind::Background)
        },
        Fx::Program { passes, pad } => Effect::program(
            passes
                .iter()
                .map(|pass| ProgramPass {
                    downscale: pass.downscale,
                    params: pass.params.clone(),
                    ..ProgramPass::new(&pass.source, &pass.first)
                })
                .collect(),
            *pad,
        ),
    }
}

thread_local! {
    /// The time and number of the calls this plugin thread has made into the compositor through the stage, since the shell
    /// last read them ([`take_calls`]): what a turn spends waiting on the compositor and the tree.
    static CALLS: std::cell::Cell<(std::time::Duration, u32)> = const { std::cell::Cell::new((std::time::Duration::ZERO, 0)) };
}

/// Runs one call into the compositor and adds its wall time to the turn's tally.
fn timed<R>(call: impl FnOnce() -> R) -> R {
    let started = std::time::Instant::now();
    let answer = call();
    let spent = started.elapsed();
    CALLS.with(|calls| {
        let (time, count) = calls.get();
        calls.set((time + spent, count + 1));
    });
    answer
}

/// The wall time and the number of the stage calls made since the last call of this function.
pub(crate) fn take_calls() -> (std::time::Duration, u32) {
    CALLS.with(|calls| calls.replace((std::time::Duration::ZERO, 0)))
}

impl Stage for GnoblinStage {
    fn outputs(&mut self) -> Result<Vec<OutputInfo>> {
        timed(|| {
            let screens = self.host.outputs().map_err(|e| fail("the outputs", e))?;
            Ok(screens
                .iter()
                .map(|screen| OutputInfo {
                    id: nid(screen.id()),
                    connector: screen.get_text("connector").unwrap_or_default(),
                    x: screen.get_f64("x").unwrap_or(0.0),
                    y: screen.get_f64("y").unwrap_or(0.0),
                    width: screen.get_f64("width").unwrap_or(0.0),
                    height: screen.get_f64("height").unwrap_or(0.0),
                    scale: screen.get_f64("output_scale").unwrap_or(1.0),
                    enabled: screen.get_bool("enabled").unwrap_or(true),
                    primary: screen.get_bool("primary").unwrap_or(false),
                })
                .collect())
        })
    }

    fn create_buffer(&mut self, name: &str) -> Result<Nid> {
        timed(|| self.make("buffer", name, true))
    }

    fn create_group(&mut self, name: &str) -> Result<Nid> {
        timed(|| self.make("node", name, false))
    }

    fn create_view(&mut self, name: &str) -> Result<Nid> {
        timed(|| self.make("view", name, false))
    }

    fn insert_top(&mut self, node: Nid) -> Result<()> {
        timed(|| {
            let result = self.node(node).and_then(|held| {
                self.host
                    .insert_on_top(held)
                    .map_err(|e| fail_on_nodes("insert", &e))
            });
            self.checked(&[node], result)
        })
    }

    fn insert_into(&mut self, node: Nid, parent: Nid) -> Result<()> {
        timed(|| {
            let result = self.node(node).and_then(|held| {
                // A node of ours, or any other node of the tree (a window the compositor made).
                let foreign;
                let parent = match self.nodes.get(&parent) {
                    Some((ours, _)) => ours,
                    None => {
                        foreign = self.host.node(NodeId(parent.0));
                        &foreign
                    }
                };
                held.insert_into(parent, None)
                    .map_err(|e| fail_on_nodes("insert", &e))
            });
            // Only the node being put is ours to settle: a parent that is not ours and is gone is a plain refusal.
            let nodes = if self.nodes.contains_key(&parent) {
                vec![node, parent]
            } else {
                vec![node]
            };
            self.checked(&nodes, result)
        })
    }

    fn destroy(&mut self, node: Nid) -> Result<()> {
        timed(|| {
            // Whoever destroys a node no longer wants to hear that it left.
            self.ours.borrow_mut().remove(&node.0);
            let Some((node, subscription)) = self.nodes.remove(&node) else {
                return Ok(());
            };
            if let Some(subscription) = subscription {
                let _ = subscription.unsubscribe();
            }
            let id = node.id().0;
            match node.destroy() {
                Err(error) if error.kind() == ErrorKind::NoSuchNode => Ok(()),
                Ok(()) => {
                    *self.silenced.borrow_mut().entry(id).or_insert(0) += 1;
                    Ok(())
                }
                other => other.map_err(|e| fail("destroy", e)),
            }
        })
    }

    fn set(&mut self, node: Nid, property: &str, value: Val) -> Result<()> {
        timed(|| {
            let result = self.node(node).and_then(|held| {
                let written = match value {
                    Val::Bool(value) => held.set(property, value),
                    Val::Num(value) => held.set(property, value),
                    Val::Text(value) => held.set(property, value),
                    Val::Node(value) => held.set(property, NodeId(value.0)),
                    Val::List(value) => held.set(property, value),
                };
                written.map_err(|e| fail_on_nodes(property, &e))
            });
            self.checked(&[node], result)
        })
    }

    fn get_num(&mut self, node: Nid, property: &str) -> Option<f64> {
        timed(|| self.node(node).ok()?.get_f64(property).ok())
    }

    fn set_timed(&mut self, node: Nid, property: &str, value: f64, timing: &Timed) -> Result<()> {
        timed(|| {
            let timing = Timing {
                seconds: timing.seconds,
                delay: timing.delay,
                tween: None,
                samples: timing.samples.clone(),
            };
            let result = self.node(node).and_then(|held| {
                held.set_timed(property, value, &timing)
                    .map_err(|e| fail_on_nodes(property, &e))
            });
            self.checked(&[node], result)
        })
    }

    fn set_timed_list(
        &mut self,
        node: Nid,
        property: &str,
        value: &[f64],
        timing: &Timed,
    ) -> Result<()> {
        timed(|| {
            let timing = Timing {
                seconds: timing.seconds,
                delay: timing.delay,
                tween: None,
                samples: timing.samples.clone(),
            };
            let result = self.node(node).and_then(|held| {
                held.set_timed(property, value.to_vec(), &timing)
                    .map_err(|e| fail_on_nodes(property, &e))
            });
            self.checked(&[node], result)
        })
    }

    fn set_effects(&mut self, node: Nid, effects: &[Fx]) -> Result<()> {
        timed(|| {
            let program = |fx: &&Fx| matches!(fx, Fx::Program { .. });
            let wants_programs = effects.iter().any(|fx| program(&fx));
            if wants_programs && !self.programs_refused {
                let all: Vec<Effect> = effects.iter().map(effect).collect();
                let first = self.write_effects(node, &all);
                if first.is_ok() {
                    return first;
                }
                // The compositor answers a write of a shader source it switched off for the session (its frame-cost watchdog,
                // which a slow renderer trips) with a refusal of the whole list. The card keeps its corners, shadow and border:
                // the list is written again without the backdrop blur, and no later write asks for it.
                let plain: Vec<Effect> = effects
                    .iter()
                    .filter(|fx| !program(fx))
                    .map(effect)
                    .collect();
                if self.write_effects(node, &plain).is_ok() {
                    self.programs_refused = true;
                    self.host.log_at(
                        gnoblin::LogLevel::Warn,
                        "shell: the compositor refused the backdrop blur; cards draw without it from now on",
                    );
                    return Ok(());
                }
                return first;
            }
            let plain: Vec<Effect> = effects
                .iter()
                .filter(|fx| !self.programs_refused || !program(fx))
                .map(effect)
                .collect();
            self.write_effects(node, &plain)
        })
    }

    fn set_pixels(&mut self, node: Nid, picture: &Picture<'_>) -> Result<()> {
        timed(|| {
            let pixels = Pixels {
                width: picture.width,
                height: picture.height,
                rows: picture.rows,
                damage: picture.damage,
            };
            let result = self.node(node).and_then(|held| {
                held.set_pixels(&pixels)
                    .map_err(|e| fail_on_nodes("pixels", &e))
            });
            self.checked(&[node], result)
        })
    }

    fn effect_kinds(&mut self) -> Vec<String> {
        timed(|| {
            match self.seat().and_then(|seat| {
                seat.get("effect_kinds")
                    .map_err(|e| fail("effect_kinds", e))
            }) {
                Ok(Value::Texts(kinds)) => kinds,
                _ => Vec::new(),
            }
        })
    }

    fn reduced_motion(&mut self) -> bool {
        timed(|| {
            self.seat()
                .ok()
                .and_then(|seat| seat.get_bool("reduced_motion").ok())
                .unwrap_or(false)
        })
    }

    fn focus(&mut self) -> Option<Nid> {
        timed(|| {
            self.seat()
                .ok()?
                .get_node("focus")
                .ok()
                .flatten()
                .map(|node| nid(node.id()))
        })
    }

    fn set_focus(&mut self, node: Option<Nid>) -> Result<()> {
        timed(|| {
            let id = node.map_or(NodeId::NIL, |node| NodeId(node.0));
            self.seat()?.set("focus", id).map_err(|e| fail("focus", e))
        })
    }

    fn when_answered(&mut self, token: u64) -> Result<()> {
        let (events, wake) = (Rc::clone(&self.events), Rc::clone(&self.wake));
        self.host
            .flush(move |_| {
                events.borrow_mut().push(Event::Answered(token));
                wake();
            })
            .map(|_| ())
            .map_err(|e| fail("flush", e))
    }

    fn grab(&mut self, node: Nid, scope: GrabScope) -> Result<GrabId> {
        timed(|| {
            let scope = match scope {
                GrabScope::Keyboard => gnoblin::input::GrabScope::Keyboard,
                GrabScope::Pointer => gnoblin::input::GrabScope::Pointer,
                GrabScope::Both => gnoblin::input::GrabScope::Both,
            };
            let held = self.node(node)?;
            let granted = self
                .host
                .grab_input(held, scope)
                .map_err(|e| fail_on_nodes("grab", &e));
            let subscription = self.checked(&[node], granted)?;
            let id = self.next_grab;
            self.next_grab += 1;
            self.grabs.insert(id, subscription);
            Ok(GrabId(id))
        })
    }

    fn release(&mut self, grab: GrabId) {
        timed(|| {
            if let Some(subscription) = self.grabs.remove(&grab.0) {
                let _ = subscription.unsubscribe();
            }
        })
    }

    fn set_cursor(&mut self, shape: &str) -> Result<()> {
        timed(|| {
            self.seat()?
                .set("cursor_shape", shape)
                .map_err(|e| fail("cursor", e))
        })
    }

    fn reserve(&mut self, output: Nid, insets: [u32; 4]) -> Result<()> {
        timed(|| {
            if self.desks.is_none() {
                let objects = self.g.objects().map_err(|e| fail("objects", e))?;
                let std = objects.std().map_err(|e| fail("std", e))?;
                self.desks = Some(Desks::get(&std).map_err(|e| fail("desks", e))?);
            }
            let desks = self
                .desks
                .as_ref()
                .ok_or_else(|| StageError::new("desks is not there"))?;
            let [top, right, bottom, left] = insets.map(u64::from);
            desks
                .reserve(output.0, top, right, bottom, left)
                .map_err(|e| fail("reserve", e))
        })
    }

    fn take_events(&mut self) -> Vec<Event> {
        let mut events = std::mem::take(&mut *self.events.borrow_mut());
        // A node is reported once, and the stage lets go of it with the report.
        events.retain(|event| match event {
            Event::NodeGone(node) => {
                self.ours.borrow_mut().remove(&node.0);
                match self.nodes.remove(node) {
                    Some((_, subscription)) => {
                        if let Some(subscription) = subscription {
                            let _ = subscription.unsubscribe();
                        }
                        true
                    }
                    None => false,
                }
            }
            _ => true,
        });
        events
    }

    fn log(&mut self, level: Level, message: &str) {
        let level = match level {
            Level::Info => LogLevel::Info,
            Level::Warn => LogLevel::Warn,
        };
        self.host.log_at(level, message);
    }
}
