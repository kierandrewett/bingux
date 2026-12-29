//! The motion of every window of the session: what starts when one opens and when one is closed, and what is put back if the plugin
//! stops in the middle.
//!
//! Every motion is two timed writes on the window's node, `scale` and `opacity`, each on the sampled curve of its own
//! ([`crate::curve`]). A timed write starts from the value the node is drawn with and replaces the one that plays on the same
//! property, so a close that arrives while a window opens carries it on from where it is, and the node is never written to a value
//! it was not drawn at. The pivot is the one thing written outright, and only while nothing is playing: scaling about another point
//! would move a window that is part of the way through a motion.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use std::time::Instant;

use bingux_shell_host::Say;
use gnoblin::stdlib::ClientState;
use gnoblin::stdlib::prelude::*;
use gnoblin::tree::{Node, NodeId, PluginValue, Timing, Value, Window};
use gnoblin::{Gnoblin, Host, LogLevel, Val};

use crate::curve::{Kind, Shape, pivot_y};

/// How long the compositor keeps a window whose client closed it, in milliseconds, whatever the plugin does: more than the longest
/// motion by enough for a machine that is slow to draw, and short enough that a plugin that stops never leaves a window behind.
const LINGER_MS: i64 = 600;

/// How long past a motion's time the window is kept, in milliseconds, so that the last frame of it is drawn before the window goes.
const RELEASE_AFTER_MS: u32 = 60;

/// How long past a close's time the window is kept when no end of its motion was heard, in milliseconds.
const LATE_CLOSE_MS: u32 = 300;

/// How a window looks at rest: what a motion goes to or comes from.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Rest {
    scale: [f64; 3],
    opacity: f64,
}

impl Default for Rest {
    fn default() -> Self {
        Self {
            scale: [1.0; 3],
            opacity: 1.0,
        }
    }
}

/// A close that plays: the window goes when the compositor says the timed writes of it have ended.
struct Closing {
    /// How many of its timed writes have not ended.
    remaining: usize,
    since: Instant,
    millis: f64,
}

/// What the plugin knows of a window.
struct Tracked {
    rest: Rest,
    /// The room the frame takes above the window, as last seen: the pivot is in the middle of both.
    top: f64,
    /// The motion that plays on the window now, by its number; `None` when it has ended.
    playing: Option<u64>,
    closing: Option<Closing>,
}

/// What the plugin keeps of each window, shared with the timers that end its motions.
type Windows = Rc<RefCell<HashMap<NodeId, Tracked>>>;

/// How many motions `window-motion::history` remembers.
const HISTORY: usize = 64;

/// One motion that was started, for `window-motion::history`.
struct Started {
    window: u64,
    kind: &'static str,
    /// When the plugin wrote it, in nanoseconds of `CLOCK_MONOTONIC`: the clock of `time.monotonic()` of a test and of the frame
    /// recorder.
    at_ns: u128,
    millis: f64,
}

/// The plugin: what it keeps of each window, and the number of the last motion it started.
pub struct Motion {
    g: Gnoblin,
    windows: Windows,
    serial: Cell<u64>,
    history: Rc<RefCell<VecDeque<Started>>>,
}

impl Motion {
    /// Starts listening: a window that opens is moved in, and one that is closed is moved out.
    ///
    /// # Errors
    ///
    /// A subscription to the compositor was refused.
    pub fn install(g: &Gnoblin) -> gnoblin::Result<Rc<Self>> {
        let motion = Rc::new(Self {
            g: g.clone(),
            windows: Rc::new(RefCell::new(HashMap::new())),
            serial: Cell::new(0),
            history: Rc::new(RefCell::new(VecDeque::new())),
        });
        let host = g.host();
        {
            let motion = Rc::clone(&motion);
            host.on_node_created("window", move |host, node| motion.opened(host, node.id()))?;
        }
        {
            let motion = Rc::clone(&motion);
            host.on_class_property_changed("window", "closed", move |host, node, value| {
                if value.as_bool() == Some(true) {
                    motion.closed(host, node.id());
                }
            })?;
        }
        {
            let motion = Rc::clone(&motion);
            host.on_node_destroyed("window", move |_, node| {
                motion.windows.borrow_mut().remove(&node.id());
            })?;
        }
        {
            let motion = Rc::clone(&motion);
            host.on_shutdown(move |host| motion.stop(host))?;
        }
        {
            // The compositor says when a timed write is over, by its own clock: a close is over when its writes are, not when a
            // timer of the plugin's says, which a machine that draws late would beat.
            let motion = Rc::clone(&motion);
            host.on_signal_named("tree", "track_ended", move |host, event| {
                let Some(PluginValue::Uint(node)) = event.value(0) else {
                    return;
                };
                let completed = matches!(event.value(2), Some(PluginValue::Text(reason)) if reason == "completed");
                motion.track_ended(host, NodeId(node), completed);
            })?;
        }
        {
            // What was started and when, in order: how a session test reads a motion after it has ended.
            let history = Rc::clone(&motion.history);
            host.export("window-motion::history", move |_| {
                Ok(Val::Text(history_json(&history.borrow())))
            })?;
        }
        // The windows that were open before the plugin started take no motion in, and go the way the others do.
        for window in host.windows()? {
            if let Err(error) = motion.arm(&window) {
                motion.warn("could not take over a window that was open", &error);
            }
        }
        Ok(motion)
    }

    fn warn(&self, what: &str, error: &dyn std::fmt::Display) {
        self.g
            .host()
            .say(LogLevel::Warn, &format!("window-motion: {what}: {error}"));
    }

    /// Makes the window one the plugin keeps for its close motion, and notes how it looks at rest.
    fn arm(&self, window: &Window) -> gnoblin::Result<()> {
        window.set_linger_ms(LINGER_MS)?;
        let rest = Rest {
            scale: scale_of(window)?,
            opacity: window.get_f64("opacity")?,
        };
        self.windows
            .borrow_mut()
            .entry(window.id())
            .or_insert(Tracked {
                rest,
                top: 0.0,
                playing: None,
                closing: None,
            });
        Ok(())
    }

    /// A window has its first picture.
    fn opened(&self, host: &Host, id: NodeId) {
        if let Err(error) = self.open(host, id) {
            self.warn("a window's opening did not start", &error);
        }
    }

    fn open(&self, host: &Host, id: NodeId) -> gnoblin::Result<()> {
        let window = host.window(id)?;
        self.arm(&window)?;
        let kind = if is_dialog(&window) {
            Kind::DialogOpen
        } else {
            Kind::Open
        };
        self.play(host, &window, kind)?;
        Ok(())
    }

    /// A window's client closed it, and the compositor keeps what it last drew.
    fn closed(&self, host: &Host, id: NodeId) {
        if !self.windows.borrow().contains_key(&id) {
            return;
        }
        if let Err(error) = self.close(host, id) {
            self.warn("a window's closing did not start", &error);
            let _ = host.window(id).and_then(|window| window.release());
        }
    }

    fn close(&self, host: &Host, id: NodeId) -> gnoblin::Result<()> {
        let window = host.window(id)?;
        // A window nobody can see has nothing to show going.
        let seen = window.is_visible()? && !window.is_minimised()?;
        let kind = if is_dialog(&window) {
            Kind::DialogClose
        } else {
            Kind::Close
        };
        if !(seen && self.play(host, &window, kind)?) {
            let why = if seen {
                "motion is reduced"
            } else {
                "nobody can see it"
            };
            host.say(
                LogLevel::Info,
                &format!("window-motion: window {} goes at once: {why}", id.0),
            );
            window.release()?;
        }
        Ok(())
    }

    /// Plays `kind` on `window`, from what it looks like now. `false`, with nothing written, when motion is reduced.
    fn play(&self, host: &Host, window: &Window, kind: Kind) -> gnoblin::Result<bool> {
        let spec = kind.spec();
        let millis = self.g.motion(spec.millis).unwrap_or(0.0);
        if millis <= 0.0 {
            return Ok(false);
        }
        let id = window.id();
        let (rest, idle, top) = {
            let windows = self.windows.borrow();
            let Some(tracked) = windows.get(&id) else {
                return Ok(false);
            };
            (tracked.rest, tracked.playing.is_none(), tracked.top)
        };
        let arrives = kind.arrives();
        if idle {
            // Nothing is scaled while nothing plays, so the pivot may move: a window that was resized since is scaled about the
            // middle of what it is now.
            let top = self.frame_top(id).unwrap_or(top);
            if let Some(tracked) = self.windows.borrow_mut().get_mut(&id) {
                tracked.top = top;
            }
            window.set("pivot_x", 0.5)?;
            window.set("pivot_y", pivot_y(window.get_f64("height")?, top))?;
        }
        let away_scale = [
            rest.scale[0] * spec.away_scale[0],
            rest.scale[1] * spec.away_scale[1],
            rest.scale[2],
        ];
        let away_opacity = spec.away_opacity.map(|share| rest.opacity * share);
        if arrives {
            // The first frame of an opening shows the away look: it is written outright, and the rest follows as timed writes.
            window.set("scale", away_scale.to_vec())?;
            if let Some(opacity) = away_opacity {
                window.set("opacity", opacity)?;
            }
        }
        let (scale_to, opacity_to) = if arrives {
            (rest.scale.to_vec(), Some(rest.opacity))
        } else {
            (away_scale.to_vec(), away_opacity)
        };
        let seconds = millis / 1000.0;
        window.set_timed("scale", scale_to, &timing(seconds, spec.scale))?;
        if let Some(opacity) = opacity_to {
            window.set_timed("opacity", opacity, &timing(seconds, spec.opacity))?;
        }
        let number = self.serial.get() + 1;
        self.serial.set(number);
        if let Some(tracked) = self.windows.borrow_mut().get_mut(&id) {
            tracked.playing = Some(number);
            tracked.closing = (!arrives).then_some(Closing {
                remaining: 1 + usize::from(opacity_to.is_some()),
                since: Instant::now(),
                millis,
            });
        }
        // The timer is for a motion whose end is never heard of: an open clears its mark with it, and a close that is still
        // there then goes, as the compositor lets it go at the end of its `linger_ms` in any case.
        let after = millis.ceil() as u32
            + if arrives {
                RELEASE_AFTER_MS
            } else {
                LATE_CLOSE_MS
            };
        self.note(id, kind, millis);
        let windows = Rc::clone(&self.windows);
        host.after(after, move |host| {
            let ended = {
                let mut windows = windows.borrow_mut();
                windows
                    .get_mut(&id)
                    .filter(|tracked| tracked.playing == Some(number))
                    .map(|tracked| tracked.playing = None)
                    .is_some()
            };
            // A window that was closed goes with its motion. One that opened is left as the motion ended.
            if ended && !arrives {
                let _ = host.window(id).and_then(|window| window.release());
            }
        })?;
        Ok(true)
    }

    /// Records a motion that was started, and says so in the log.
    fn note(&self, id: NodeId, kind: Kind, millis: f64) {
        let name = kind.name();
        let at_ns = rustix::time::clock_gettime(rustix::time::ClockId::Monotonic);
        let at_ns = u128::try_from(at_ns.tv_sec).unwrap_or(0) * 1_000_000_000
            + u128::try_from(at_ns.tv_nsec).unwrap_or(0);
        let mut history = self.history.borrow_mut();
        if history.len() == HISTORY {
            history.pop_front();
        }
        history.push_back(Started {
            window: id.0,
            kind: name,
            at_ns,
            millis,
        });
        self.g.host().say(
            LogLevel::Info,
            &format!("window-motion: window {} {name} over {millis} ms", id.0),
        );
    }

    /// A timed write of the plugin's has ended. The close of `id` goes when its last write ended by reaching its target, and not
    /// before its time has gone by on the clock of the machine: an end heard earlier is of a write that a close took over.
    fn track_ended(&self, host: &Host, id: NodeId, completed: bool) {
        let release = {
            let mut windows = self.windows.borrow_mut();
            let Some(tracked) = windows.get_mut(&id) else {
                return;
            };
            let Some(closing) = tracked.closing.as_mut() else {
                return;
            };
            if !completed || closing.since.elapsed().as_secs_f64() * 1000.0 < closing.millis * 0.9 {
                return;
            }
            closing.remaining = closing.remaining.saturating_sub(1);
            if closing.remaining > 0 {
                return;
            }
            tracked.closing = None;
            tracked.playing = None;
            true
        };
        if release {
            let _ = host.window(id).and_then(|window| window.release());
        }
    }

    /// The room the frame takes above the window: the inset the plugin that draws frames wrote, when the client is there to ask.
    fn frame_top(&self, id: NodeId) -> Option<f64> {
        let std = self.g.objects().ok()?.std().ok()?;
        let wanted = id.0.to_string();
        let client = self
            .g
            .clients()
            .ok()?
            .to_list()
            .ok()?
            .into_iter()
            .find(|client| client.id().is_ok_and(|held| held == wanted))?;
        ClientState::of(&std, &client)
            .ok()?
            .inset()
            .ok()?
            .map(|inset| inset.top)
    }

    /// The plugin stops: a window part of the way in is put at rest, and a window that is going goes.
    fn stop(&self, host: &Host) {
        let playing: Vec<(NodeId, Rest)> = self
            .windows
            .borrow()
            .iter()
            .filter(|(_, tracked)| tracked.playing.is_some())
            .map(|(id, tracked)| (*id, tracked.rest))
            .collect();
        for (id, rest) in playing {
            let Ok(window) = host.window(id) else {
                continue;
            };
            if window.is_closed().unwrap_or(false) {
                let _ = window.release();
                continue;
            }
            let _ = window.set("scale", rest.scale.to_vec());
            let _ = window.set("opacity", rest.opacity);
        }
    }
}

/// The write of a motion: `seconds` along the curve of `shape`.
fn timing(seconds: f64, shape: Shape) -> Timing {
    Timing {
        seconds,
        delay: 0.0,
        tween: None,
        samples: shape.samples(),
    }
}

/// A window with a parent: a dialog of another window.
fn is_dialog(window: &Window) -> bool {
    window
        .kind()
        .is_ok_and(|kind| kind == "dialog" || kind == "modal")
}

fn scale_of(node: &Node) -> gnoblin::Result<[f64; 3]> {
    let value = node.get("scale")?;
    Ok(match value {
        Value::List(list) if list.len() >= 3 => [list[0], list[1], list[2]],
        _ => [1.0; 3],
    })
}

/// The history as JSON: an array of `{window, kind, at_ns, millis}`, oldest first.
fn history_json(history: &VecDeque<Started>) -> String {
    let rows: Vec<String> = history
        .iter()
        .map(|started| {
            format!(
                "{{\"window\":{},\"kind\":\"{}\",\"at_ns\":{},\"millis\":{}}}",
                started.window, started.kind, started.at_ns, started.millis
            )
        })
        .collect();
    format!("[{}]", rows.join(","))
}
