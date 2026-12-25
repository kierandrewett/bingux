//! The motion of a window that minimises into the dock and comes back out of it (`design/surfaces/window-tools.md`, "Window motion").
//!
//! A window that is minimised is hidden at once; the picture a person sees going into the dock is a ghost of it: a `view` node of the
//! window (and one of each part of its frame that hangs outside it, the title bar) in a holder node, which the compositor moves, scales
//! and fades along the curve this file samples. The ghost starts in the commit that hides the window, so the window never goes
//! missing for a frame, and it is destroyed when the motion ends. A restored window shows at its place at once, held clear
//! (`opacity` 0) while the ghost grows out of the dock, and given back the opacity it had when the ghost is gone. A window rule's
//! opacity is a factor of its own in the compositor (`rule_opacity`, multiplied with the node's), so it is never touched.
//!
//! The numbers are those the QML shell had (a dock-aware minimise and restore, set in its compositor's configuration):
//!
//! | what                | value                                                                                            |
//! | ------------------- | ------------------------------------------------------------------------------------------------ |
//! | duration            | 400 ms                                                                                           |
//! | curve               | ease-out-expo, `1 - 2^(-10 t)`, 1 at the end                                                     |
//! | origin of the scale | the top left corner of the window's frame                                                        |
//! | minimise            | the frame goes to the dock icon's rectangle (position and size) while its opacity goes 1 to 0    |
//! | restore             | the frame comes from the dock icon's rectangle to its place at full opacity                      |
//! | no icon             | the frame goes to the top left corner of its output at scale 0 (and comes from there)            |
//! | fills its output    | no travel: it fades 1 to 0 in place, and 0 to 1 when it comes back                               |
//!
//! Reduced motion makes both instant. Where the dock icon is comes from the dock's `dock::tile` export, which answers for the tile
//! that holds a window.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use bingux_shell_host::Say;
use gnoblin::stdlib::ClientState;
use gnoblin::stdlib::prelude::*;
use gnoblin::tree::{Node, NodeId, Timing};
use gnoblin::{Gnoblin, Host, LogLevel, Val};

/// How long a window takes to go into the dock or come out of it, in milliseconds.
pub const MOTION_MS: f64 = 400.0;

/// How many steps the curve is sampled in. The compositor interpolates linearly between the samples; with 96 the largest gap to
/// the true curve is under 0.3 % of the travel.
pub const STEPS: usize = 96;

/// How long the ghost is kept past the motion, in milliseconds, so the last frame of it is drawn before it goes.
const LINGER_MS: u32 = 60;

/// Ease-out-expo: fast away, slow into place. 1 at the end exactly.
pub fn ease_out_expo(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    if t >= 1.0 {
        1.0
    } else {
        1.0 - 2f64.powf(-10.0 * t)
    }
}

/// The curve as the compositor takes it: `STEPS + 1` progress samples, 0 first and 1 last.
pub fn samples() -> Vec<f64> {
    (0..=STEPS)
        .map(|step| ease_out_expo(step as f64 / STEPS as f64))
        .collect()
}

/// A window and the frame round it, in global logical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// Where the motion takes the frame, or brings it from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Target {
    /// The rectangle of the dock icon.
    Icon(Frame),
    /// The top left corner of the window's output: the dock has no icon for the window.
    Corner(f64, f64),
    /// The window fills its output: it fades where it is.
    Fade,
}

/// How the ghost stands at one end of the motion.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub x: f64,
    pub y: f64,
    pub scale_x: f64,
    pub scale_y: f64,
    pub opacity: f64,
}

/// The start and the end of a motion.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plan {
    pub from: Pose,
    pub to: Pose,
}

impl Plan {
    /// Whether the ghost moves or scales at all, as against fading in place.
    pub fn travels(&self) -> bool {
        self.from.x != self.to.x
            || self.from.y != self.to.y
            || self.from.scale_x != self.to.scale_x
            || self.from.scale_y != self.to.scale_y
    }
}

/// The motion of `frame` into the target (`minimising`) or out of it.
pub fn plan(frame: Frame, target: Target, minimising: bool) -> Plan {
    let rest = |opacity| Pose {
        x: frame.x,
        y: frame.y,
        scale_x: 1.0,
        scale_y: 1.0,
        opacity,
    };
    let (away, fade_only) = match target {
        Target::Icon(icon) => (
            Pose {
                x: icon.x,
                y: icon.y,
                scale_x: icon.width / frame.width,
                scale_y: icon.height / frame.height,
                opacity: 1.0,
            },
            false,
        ),
        Target::Corner(x, y) => (
            Pose {
                x,
                y,
                scale_x: 0.0,
                scale_y: 0.0,
                opacity: 1.0,
            },
            false,
        ),
        Target::Fade => (rest(1.0), true),
    };
    match (minimising, fade_only) {
        (true, true) => Plan {
            from: rest(1.0),
            to: rest(0.0),
        },
        (false, true) => Plan {
            from: rest(0.0),
            to: rest(1.0),
        },
        // The travel: the opacity goes 1 to 0 on the way in and stays 1 on the way out.
        (true, false) => Plan {
            from: rest(1.0),
            to: Pose {
                opacity: 0.0,
                ..away
            },
        },
        (false, false) => Plan {
            from: away,
            to: rest(1.0),
        },
    }
}

/// What a window's ghost is made of, and what to give back to the window when it ends.
struct Ghost {
    holder: Node,
    /// The opacity the window had before a restore held it clear, to give back; `None` when the window was not held.
    held_clear: Option<f64>,
    serial: u64,
}

/// The motion of every window of the session.
pub struct Motion {
    g: Gnoblin,
    ghosts: RefCell<HashMap<NodeId, Ghost>>,
    serial: Cell<u64>,
}

impl Motion {
    /// Starts listening: a window that is minimised or brought back gets its ghost.
    ///
    /// # Errors
    ///
    /// A subscription to the compositor was refused.
    pub fn install(g: &Gnoblin) -> gnoblin::Result<Rc<Self>> {
        let motion = Rc::new(Self {
            g: g.clone(),
            ghosts: RefCell::new(HashMap::new()),
            serial: Cell::new(0),
        });
        let host = g.host();
        {
            let motion = Rc::clone(&motion);
            host.on_class_property_changed("window", "minimised", move |host, node, value| {
                if let Some(minimised) = value.as_bool() {
                    motion.changed(host, node, minimised);
                }
            })?;
        }
        {
            let motion = Rc::clone(&motion);
            host.on_node_destroyed("window", move |_, node| {
                motion.drop_ghost(node.id());
            })?;
        }
        {
            // A reload or a stop in the middle of a motion must not leave a window held clear.
            let motion = Rc::clone(&motion);
            host.on_shutdown(move |_| motion.clear())?;
        }
        Ok(motion)
    }

    fn warn(&self, what: &str, error: &dyn std::fmt::Display) {
        self.g.host().say(
            LogLevel::Warn,
            &format!("window-tools: the window motion {what}: {error}"),
        );
    }

    /// A window was minimised or brought back.
    fn changed(self: &Rc<Self>, host: &Host, node: &Node, minimised: bool) {
        // A motion that is cut short by the next change takes its ghost away first; the next one starts from its own start.
        self.drop_ghost(node.id());
        if self.g.motion(MOTION_MS).unwrap_or(0.0) <= 0.0 {
            return;
        }
        if let Err(error) = self.start(host, node, minimised) {
            self.warn("did not start", &error);
        }
    }

    /// The frame of the window, the facts that choose where it goes, and the ghost.
    fn start(self: &Rc<Self>, host: &Host, node: &Node, minimising: bool) -> gnoblin::Result<()> {
        let id = node.id();
        // A dialog goes with its window, and a window of a workspace that is not showing has nothing to move.
        if node.get_node("parent_window")?.is_some() {
            return Ok(());
        }
        let client = self.client(id);
        if let Some(client) = &client
            && let Some(workspace) = client.workspace()?
            && !workspace.active()?
        {
            return Ok(());
        }
        let (x, y) = (node.get_f64("x")?, node.get_f64("y")?);
        let (width, height) = (node.get_f64("width")?, node.get_f64("height")?);
        if width <= 0.0 || height <= 0.0 {
            return Ok(());
        }
        let top = client
            .as_ref()
            .and_then(|client| {
                let std = self.g.objects().ok()?.std().ok()?;
                ClientState::of(&std, client).ok()?.inset().ok()?
            })
            .map_or(0.0, |inset| inset.top);
        let frame = Frame {
            x,
            y: y - top,
            width,
            height: height + top,
        };
        let output = self.output_of(&frame);
        let fills = node.get_bool("fullscreen").unwrap_or(false)
            || output.is_some_and(|out| {
                (frame.width - out.width).abs() < 1.0 && (frame.height - out.height).abs() < 1.0
            });
        let target = if fills {
            Target::Fade
        } else if let Some(icon) = self.icon_of(id) {
            Target::Icon(icon)
        } else {
            let (cx, cy) = output.map_or((0.0, 0.0), |out| (out.x, out.y));
            Target::Corner(cx, cy)
        };
        let plan = plan(frame, target, minimising);
        let seconds = MOTION_MS / 1000.0;

        // The ghost: a holder at the frame's top left, which carries the motion, and a picture of the window and of each part of
        // its frame in it.
        let holder = host.create_node("node")?;
        holder.set("name", "window-motion")?;
        holder.set("input", false)?;
        holder.set("x", plan.from.x)?;
        holder.set("y", plan.from.y)?;
        holder.set("scale", vec![plan.from.scale_x, plan.from.scale_y, 1.0])?;
        holder.set("opacity", plan.from.opacity)?;
        let made = self.fill(host, node, &holder, (width, height), top);
        if let Err(error) = made {
            let _ = holder.destroy();
            return Err(error);
        }
        host.insert_on_top(&holder)?;
        let timing = Timing {
            seconds,
            delay: 0.0,
            tween: None,
            samples: samples(),
        };
        if plan.travels() {
            holder.set_timed("x", plan.to.x, &timing)?;
            holder.set_timed("y", plan.to.y, &timing)?;
            holder.set_timed(
                "scale",
                vec![plan.to.scale_x, plan.to.scale_y, 1.0],
                &timing,
            )?;
        }
        if plan.from.opacity != plan.to.opacity {
            holder.set_timed("opacity", plan.to.opacity, &timing)?;
        }

        // A window that comes back is at its place and drawn already: it stays clear until the ghost has landed on it.
        // Its own opacity is kept and given back: the compositor folds a window rule's opacity in beside it (`rule_opacity`, a field of
        // its own), so what is written here is the window node's base value, which a plugin or the window itself may have set.
        let kept = if minimising {
            None
        } else {
            let before = node.get_f64("opacity").unwrap_or(1.0);
            node.set("opacity", 0.0)?;
            Some(before)
        };
        let serial = self.serial.get() + 1;
        self.serial.set(serial);
        self.ghosts.borrow_mut().insert(
            id,
            Ghost {
                holder,
                held_clear: kept,
                serial,
            },
        );
        let motion = Rc::clone(self);
        host.after(MOTION_MS as u32 + LINGER_MS, move |_| {
            motion.finish(id, serial)
        })?;
        Ok(())
    }

    /// The window's picture, and a picture of each node of its frame that hangs above it, in `holder`. The frame's top left is the
    /// holder's origin, so the window is `top` pixels down in it.
    fn fill(
        &self,
        host: &Host,
        window: &Node,
        holder: &Node,
        size: (f64, f64),
        top: f64,
    ) -> gnoblin::Result<()> {
        let mut parts: Vec<(NodeId, f64, f64, f64, f64)> =
            vec![(window.id(), 0.0, top, size.0, size.1)];
        for child in window.children()? {
            if child.class_name().is_ok_and(|class| class == "buffer")
                && child.get_bool("visible").unwrap_or(true)
                && child.get_f64("y").unwrap_or(0.0) < 0.0
            {
                parts.push((
                    child.id(),
                    child.get_f64("x").unwrap_or(0.0),
                    child.get_f64("y").unwrap_or(0.0) + top,
                    child.get_f64("width").unwrap_or(0.0),
                    child.get_f64("height").unwrap_or(0.0),
                ));
            }
        }
        for (source, x, y, width, height) in parts {
            if width <= 0.0 || height <= 0.0 {
                continue;
            }
            let view = host.create_node("view")?;
            view.set("input", false)?;
            view.set("transparent", true)?;
            view.set("x", x)?;
            view.set("y", y)?;
            view.set("width", width)?;
            view.set("height", height)?;
            view.set("source", source)?;
            if let Err(error) = view.insert_into(holder, None) {
                let _ = view.destroy();
                return Err(error.into());
            }
        }
        Ok(())
    }

    /// The motion is over: the ghost goes and the window has its opacity back.
    fn finish(&self, id: NodeId, serial: u64) {
        let current = self
            .ghosts
            .borrow()
            .get(&id)
            .is_some_and(|ghost| ghost.serial == serial);
        if current {
            self.drop_ghost(id);
        }
    }

    /// Takes a window's ghost away and gives the window the opacity a restore held back.
    fn drop_ghost(&self, id: NodeId) {
        let Some(ghost) = self.ghosts.borrow_mut().remove(&id) else {
            return;
        };
        let _ = ghost.holder.destroy();
        if let Some(opacity) = ghost.held_clear {
            let _ = self.g.host().node(id).set("opacity", opacity);
        }
    }

    /// Takes every ghost away.
    fn clear(&self) {
        let ids: Vec<NodeId> = self.ghosts.borrow().keys().copied().collect();
        for id in ids {
            self.drop_ghost(id);
        }
    }

    fn client(&self, id: NodeId) -> Option<gnoblin::Client> {
        let wanted = id.0.to_string();
        self.g
            .clients()
            .ok()?
            .to_list()
            .ok()?
            .into_iter()
            .find(|client| client.id().is_ok_and(|held| held == wanted))
    }

    /// The output that holds the middle of `frame`.
    fn output_of(&self, frame: &Frame) -> Option<Frame> {
        let (cx, cy) = (frame.x + frame.width / 2.0, frame.y + frame.height / 2.0);
        self.g
            .outputs()
            .ok()?
            .to_list()
            .ok()?
            .iter()
            .filter(|output| output.enabled().unwrap_or(true))
            .filter_map(|output| {
                Some(Frame {
                    x: output.x().ok()?,
                    y: output.y().ok()?,
                    width: output.width().ok()?,
                    height: output.height().ok()?,
                })
            })
            .find(|out| {
                cx >= out.x && cx < out.x + out.width && cy >= out.y && cy < out.y + out.height
            })
    }

    /// The dock icon of the tile that holds the window, when the dock runs and has one.
    fn icon_of(&self, id: NodeId) -> Option<Frame> {
        let answer = self
            .g
            .call_export("dock::tile", &[Val::Text(id.0.to_string())])
            .ok()?;
        let tile: serde_json::Value = serde_json::from_str(&answer).ok()?;
        if tile.get("ok")?.as_bool()? {
            Some(Frame {
                x: tile.get("x")?.as_f64()?,
                y: tile.get("y")?.as_f64()?,
                width: tile.get("width")?.as_f64()?,
                height: tile.get("height")?.as_f64()?,
            })
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: Frame = Frame {
        x: 100.0,
        y: 80.0,
        width: 800.0,
        height: 600.0,
    };
    const ICON: Frame = Frame {
        x: 500.0,
        y: 1000.0,
        width: 64.0,
        height: 64.0,
    };

    #[test]
    fn the_curve_is_ease_out_expo_with_the_ends_exact() {
        assert_eq!(ease_out_expo(0.0), 0.0);
        assert_eq!(ease_out_expo(1.0), 1.0);
        assert!(
            (ease_out_expo(0.1) - 0.5).abs() < 1e-12,
            "half way in a tenth"
        );
        assert!((ease_out_expo(0.5) - (1.0 - 2f64.powi(-5))).abs() < 1e-12);
        assert_eq!(ease_out_expo(-1.0), 0.0);
        assert_eq!(ease_out_expo(2.0), 1.0);
    }

    #[test]
    fn the_samples_run_from_nothing_to_all_and_never_go_back() {
        let samples = samples();
        assert_eq!(samples.len(), STEPS + 1);
        assert_eq!((samples[0], samples[STEPS]), (0.0, 1.0));
        assert!(samples.windows(2).all(|pair| pair[1] >= pair[0]));
    }

    #[test]
    fn linear_steps_between_the_samples_stay_within_a_third_of_a_percent_of_the_curve() {
        let samples = samples();
        let worst = (0..2000)
            .map(|step| {
                let t = f64::from(step) / 2000.0;
                let at = t * STEPS as f64;
                let (low, fraction) = (at.floor() as usize, at - at.floor());
                let high = (low + 1).min(STEPS);
                let line = samples[low] + (samples[high] - samples[low]) * fraction;
                (line - ease_out_expo(t)).abs()
            })
            .fold(0.0, f64::max);
        assert!(worst < 0.003, "{worst}");
    }

    #[test]
    fn a_minimise_goes_from_its_place_to_the_icon_and_fades_out() {
        let plan = plan(FRAME, Target::Icon(ICON), true);
        assert_eq!(
            plan.from,
            Pose {
                x: 100.0,
                y: 80.0,
                scale_x: 1.0,
                scale_y: 1.0,
                opacity: 1.0
            }
        );
        assert_eq!(
            plan.to,
            Pose {
                x: 500.0,
                y: 1000.0,
                scale_x: 64.0 / 800.0,
                scale_y: 64.0 / 600.0,
                opacity: 0.0
            }
        );
    }

    #[test]
    fn a_restore_comes_from_the_icon_at_full_opacity_to_its_place() {
        let plan = plan(FRAME, Target::Icon(ICON), false);
        assert_eq!(plan.from.opacity, 1.0);
        assert_eq!((plan.from.x, plan.from.y), (500.0, 1000.0));
        assert_eq!((plan.from.scale_x, plan.from.scale_y), (0.08, 64.0 / 600.0));
        assert_eq!(
            plan.to,
            Pose {
                x: 100.0,
                y: 80.0,
                scale_x: 1.0,
                scale_y: 1.0,
                opacity: 1.0
            }
        );
    }

    #[test]
    fn with_no_icon_the_window_goes_to_the_corner_of_its_output_at_scale_nothing() {
        let plan = plan(FRAME, Target::Corner(1920.0, 0.0), true);
        assert_eq!((plan.to.x, plan.to.y), (1920.0, 0.0));
        assert_eq!(
            (plan.to.scale_x, plan.to.scale_y, plan.to.opacity),
            (0.0, 0.0, 0.0)
        );
    }

    #[test]
    fn a_window_that_fills_its_output_only_fades_in_place() {
        let out = plan(FRAME, Target::Fade, true);
        assert!(!out.travels());
        assert_eq!((out.from.opacity, out.to.opacity), (1.0, 0.0));
        let back = plan(FRAME, Target::Fade, false);
        assert!(!back.travels());
        assert_eq!((back.from.opacity, back.to.opacity), (0.0, 1.0));
    }
}
