//! [`Stage`] over the Gnoblin plugin SDK, for a program plugin.
//!
//! Callbacks the compositor makes (an output came, a node got input, a timed write ended) only queue an [`Event`] and call
//! the `wake` closure the plugin entry gives, which takes a turn of the shell. Nothing else in the host runs inside a
//! callback, so a panic in a content cannot happen while the SDK holds the dispatch.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gnoblin::stdlib::Desks;
use gnoblin::stdlib::prelude::*;
use gnoblin::tree::{
    Effect, EffectKind, Node, NodeId, Pixels, PluginValue, ProgramPass, Timing, Value,
};
use gnoblin::{Gnoblin, Host, LogLevel, Subscription};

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
    StageError(format!("{context}: {error}"))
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
    grabs: HashMap<u64, Subscription>,
    next_grab: u64,
    seat: Option<Node>,
    desks: Option<Desks>,
}

impl GnoblinStage {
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
        Ok(Self {
            g: g.clone(),
            host,
            events,
            wake,
            nodes: HashMap::new(),
            grabs: HashMap::new(),
            next_grab: 1,
            seat,
            desks: None,
        })
    }

    fn node(&self, node: Nid) -> Result<&Node> {
        self.nodes
            .get(&node)
            .map(|(node, _)| node)
            .ok_or_else(|| StageError(format!("node {} is not ours", node.0)))
    }

    fn seat(&self) -> Result<&Node> {
        self.seat
            .as_ref()
            .ok_or_else(|| StageError("the tree has no seat".to_owned()))
    }

    fn make(&mut self, class: &str, name: &str, listen: bool) -> Result<Nid> {
        let adopted = self
            .host
            .adopt_ephemeral_node(class, name)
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

impl Stage for GnoblinStage {
    fn outputs(&mut self) -> Result<Vec<OutputInfo>> {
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
    }

    fn create_buffer(&mut self, name: &str) -> Result<Nid> {
        self.make("buffer", name, true)
    }

    fn create_group(&mut self, name: &str) -> Result<Nid> {
        self.make("node", name, false)
    }

    fn create_view(&mut self, name: &str) -> Result<Nid> {
        self.make("view", name, false)
    }

    fn insert_top(&mut self, node: Nid) -> Result<()> {
        let node = self.node(node)?;
        self.host.insert_on_top(node).map_err(|e| fail("insert", e))
    }

    fn insert_into(&mut self, node: Nid, parent: Nid) -> Result<()> {
        let (node, parent) = (self.node(node)?, self.node(parent)?);
        node.insert_into(parent, None)
            .map_err(|e| fail("insert", e))
    }

    fn destroy(&mut self, node: Nid) -> Result<()> {
        let Some((node, subscription)) = self.nodes.remove(&node) else {
            return Ok(());
        };
        if let Some(subscription) = subscription {
            let _ = subscription.unsubscribe();
        }
        node.destroy().map_err(|e| fail("destroy", e))
    }

    fn set(&mut self, node: Nid, property: &str, value: Val) -> Result<()> {
        let node = self.node(node)?;
        let written = match value {
            Val::Bool(value) => node.set(property, value),
            Val::Num(value) => node.set(property, value),
            Val::Text(value) => node.set(property, value),
            Val::Node(value) => node.set(property, NodeId(value.0)),
            Val::List(value) => node.set(property, value),
        };
        written.map_err(|e| fail(property, e))
    }

    fn get_num(&mut self, node: Nid, property: &str) -> Option<f64> {
        self.node(node).ok()?.get_f64(property).ok()
    }

    fn set_timed(&mut self, node: Nid, property: &str, value: f64, timing: &Timed) -> Result<()> {
        let node = self.node(node)?;
        let timing = Timing {
            seconds: timing.seconds,
            delay: timing.delay,
            tween: None,
            samples: timing.samples.clone(),
        };
        node.set_timed(property, value, &timing)
            .map_err(|e| fail(property, e))
    }

    fn set_timed_list(
        &mut self,
        node: Nid,
        property: &str,
        value: &[f64],
        timing: &Timed,
    ) -> Result<()> {
        let node = self.node(node)?;
        let timing = Timing {
            seconds: timing.seconds,
            delay: timing.delay,
            tween: None,
            samples: timing.samples.clone(),
        };
        node.set_timed(property, value.to_vec(), &timing)
            .map_err(|e| fail(property, e))
    }

    fn set_effects(&mut self, node: Nid, effects: &[Fx]) -> Result<()> {
        let effects: Vec<Effect> = effects.iter().map(effect).collect();
        self.node(node)?
            .set_effects(&effects)
            .map_err(|e| fail("effects", e))
    }

    fn set_pixels(&mut self, node: Nid, picture: &Picture<'_>) -> Result<()> {
        let pixels = Pixels {
            width: picture.width,
            height: picture.height,
            rows: picture.rows,
            damage: picture.damage,
        };
        self.node(node)?
            .set_pixels(&pixels)
            .map_err(|e| fail("pixels", e))
    }

    fn effect_kinds(&mut self) -> Vec<String> {
        match self.seat().and_then(|seat| {
            seat.get("effect_kinds")
                .map_err(|e| fail("effect_kinds", e))
        }) {
            Ok(Value::Texts(kinds)) => kinds,
            _ => Vec::new(),
        }
    }

    fn reduced_motion(&mut self) -> bool {
        self.seat()
            .ok()
            .and_then(|seat| seat.get_bool("reduced_motion").ok())
            .unwrap_or(false)
    }

    fn focus(&mut self) -> Option<Nid> {
        self.seat()
            .ok()?
            .get_node("focus")
            .ok()
            .flatten()
            .map(|node| nid(node.id()))
    }

    fn set_focus(&mut self, node: Option<Nid>) -> Result<()> {
        let id = node.map_or(NodeId::NIL, |node| NodeId(node.0));
        self.seat()?.set("focus", id).map_err(|e| fail("focus", e))
    }

    fn grab(&mut self, node: Nid, scope: GrabScope) -> Result<GrabId> {
        let scope = match scope {
            GrabScope::Keyboard => gnoblin::input::GrabScope::Keyboard,
            GrabScope::Pointer => gnoblin::input::GrabScope::Pointer,
            GrabScope::Both => gnoblin::input::GrabScope::Both,
        };
        let subscription = self
            .host
            .grab_input(self.node(node)?, scope)
            .map_err(|e| fail("grab", e))?;
        let id = self.next_grab;
        self.next_grab += 1;
        self.grabs.insert(id, subscription);
        Ok(GrabId(id))
    }

    fn release(&mut self, grab: GrabId) {
        if let Some(subscription) = self.grabs.remove(&grab.0) {
            let _ = subscription.unsubscribe();
        }
    }

    fn set_cursor(&mut self, shape: &str) -> Result<()> {
        self.seat()?
            .set("cursor_shape", shape)
            .map_err(|e| fail("cursor", e))
    }

    fn reserve(&mut self, output: Nid, insets: [u32; 4]) -> Result<()> {
        if self.desks.is_none() {
            let objects = self.g.objects().map_err(|e| fail("objects", e))?;
            let std = objects.std().map_err(|e| fail("std", e))?;
            self.desks = Some(Desks::get(&std).map_err(|e| fail("desks", e))?);
        }
        let desks = self
            .desks
            .as_ref()
            .ok_or_else(|| StageError("desks is not there".to_owned()))?;
        let [top, right, bottom, left] = insets.map(u64::from);
        desks
            .reserve(output.0, top, right, bottom, left)
            .map_err(|e| fail("reserve", e))
    }

    fn take_events(&mut self) -> Vec<Event> {
        std::mem::take(&mut *self.events.borrow_mut())
    }

    fn log(&mut self, level: Level, message: &str) {
        let level = match level {
            Level::Info => LogLevel::Info,
            Level::Warn => LogLevel::Warn,
        };
        self.host.log_at(level, message);
    }
}
