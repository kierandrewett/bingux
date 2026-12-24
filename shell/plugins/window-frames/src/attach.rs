//! Modal dialogs attached to their parent: a window that is modal (`kind` `modal`: an `xdg_toplevel` with a parent that the client
//! made modal with `xdg_dialog_v1`, or an X11 window that is transient for another and sets `_NET_WM_STATE_MODAL`) is part of its
//! parent's window rather than a window of its own.
//!
//! - It is centred on its parent's frame and kept inside the parent's output. It moves with the parent and follows its size.
//! - It has no frame of its own: the parent's frame is the only one, and the dialog draws what the client draws (a window that
//!   asked for a frame is left bare too, as its title is the parent's business while it is attached).
//! - The parent is dimmed while a dialog is attached to it, by a black picture over the parent's frame at 30% (the brightness 0.7
//!   that a multiply of 0.7 gives), in over 0.5 s and out over 0.25 s. A press on the dimmed parent gives the keyboard to the
//!   dialog.
//!
//! The same rules hold for Wayland and X11 windows: both are the tree's windows with a `kind` and a `parent_window`.

use std::collections::HashMap;
use std::rc::Rc;

use gnoblin::stdlib::LayoutRect;
use gnoblin::stdlib::prelude::*;
use gnoblin::tree::{Node, NodeId, Pixels, Window};
use gnoblin::{Host, Subscription};

use crate::frame::{Shared, client_of, handles};
use crate::gesture::BTN_LEFT;

/// How dark the parent gets: the opacity of a black picture over it.
pub const DIM_OPACITY: f64 = 0.3;
/// The time the dim takes to come, in seconds.
pub const DIM_SECONDS: f64 = 0.5;
/// The time the dim takes to go, in milliseconds (and in seconds, for the fade).
pub const UNDIM_MS: u32 = 250;

/// One opaque black pixel, premultiplied: the dim stretches it over the parent.
const BLACK: [u8; 4] = [0, 0, 0, 255];

/// The dim over one parent.
struct Dim {
    node: Node,
    /// The dialogs attached to the parent, the last one first in line for the keyboard.
    dialogs: Vec<NodeId>,
    listening: Vec<Subscription>,
}

/// The attached dialogs and the dims over their parents.
#[derive(Default)]
pub struct Attach {
    /// Each attached dialog and its parent.
    dialogs: HashMap<NodeId, NodeId>,
    /// The dim over each parent that has an attached dialog.
    dims: HashMap<NodeId, Dim>,
}

impl Attach {
    /// The dialogs attached to `parent`.
    fn dialogs_of(&self, parent: NodeId) -> Vec<NodeId> {
        self.dims
            .get(&parent)
            .map(|dim| dim.dialogs.clone())
            .unwrap_or_default()
    }

    /// The parent `dialog` is attached to, while it is.
    #[must_use]
    pub fn parent_of(&self, dialog: NodeId) -> Option<NodeId> {
        self.dialogs.get(&dialog).copied()
    }

    /// Whether `parent` is dimmed.
    #[must_use]
    pub fn dimmed(&self, parent: NodeId) -> bool {
        self.dims.contains_key(&parent)
    }
}

/// The window `window` is an attached dialog of: it is modal and its parent is alive.
///
/// # Errors
///
/// The tree refuses a read.
pub fn parent_of(host: &Host, window: &Window) -> gnoblin::Result<Option<Window>> {
    if !window.is_alive() || window.kind()? != "modal" {
        return Ok(None);
    }
    let Some(parent) = window.parent_window()? else {
        return Ok(None);
    };
    match host.window(parent.id()) {
        Ok(parent) if parent.is_alive() => Ok(Some(parent)),
        _ => Ok(None),
    }
}

/// Brings the dialog `id` up to date: attaches it to `parent` (placing it and dimming the parent) or lets it go.
///
/// # Errors
///
/// The tree refuses a read or a write.
pub fn track(
    shared: &Shared,
    host: &Host,
    id: NodeId,
    parent: Option<&Window>,
) -> gnoblin::Result<()> {
    let before = shared.borrow().attach.dialogs.get(&id).copied();
    if let Some(old) = before
        && parent.is_none_or(|parent| parent.id() != old)
    {
        release(shared, host, id, old);
    }
    let Some(parent) = parent else {
        return Ok(());
    };
    if before != Some(parent.id()) {
        shared.borrow_mut().attach.dialogs.insert(id, parent.id());
        acquire(shared, host, id, parent)?;
    }
    place(shared, host, id, parent)
}

/// The window `id` is gone: a dialog lets its parent go, and a parent loses its dim with its dialogs.
pub fn gone(shared: &Shared, host: &Host, id: NodeId) {
    let parent = shared.borrow().attach.dialogs.get(&id).copied();
    if let Some(parent) = parent {
        release(shared, host, id, parent);
    }
    let orphans = shared.borrow().attach.dialogs_of(id);
    let mut frames = shared.borrow_mut();
    for dialog in orphans {
        frames.attach.dialogs.remove(&dialog);
    }
    if let Some(dim) = frames.attach.dims.remove(&id) {
        drop(frames);
        end(dim);
    }
}

/// The parent `id` moved or changed size: its dialogs are placed again and its dim covers it.
///
/// # Errors
///
/// The tree refuses a read or a write.
pub fn follow(shared: &Shared, host: &Host, id: NodeId) -> gnoblin::Result<()> {
    let dialogs = shared.borrow().attach.dialogs_of(id);
    if dialogs.is_empty() {
        return Ok(());
    }
    let parent = host.window(id)?;
    fit(shared, &parent)?;
    for dialog in dialogs {
        if host.window(dialog).is_ok() {
            place(shared, host, dialog, &parent)?;
        }
    }
    Ok(())
}

/// The frame of `parent` as a rectangle: its content and the room its frame takes above.
fn frame_rect(shared: &Shared, parent: &Window) -> gnoblin::Result<[f64; 4]> {
    let inset = shared
        .borrow()
        .frames
        .get(&parent.id())
        .map_or(0.0, |frame| f64::from(frame.bar.chrome()));
    let (x, y) = (parent.get_f64("x")?, parent.get_f64("y")?);
    let (width, height) = (parent.get_f64("width")?, parent.get_f64("height")?);
    Ok([x, y - inset, width, height + inset])
}

/// Centres the dialog `id` on `parent`'s frame and keeps it inside its output.
fn place(shared: &Shared, host: &Host, id: NodeId, parent: &Window) -> gnoblin::Result<()> {
    let dialog = host.window(id)?;
    if dialog.is_fullscreen()? || dialog.is_maximised()? {
        return Ok(());
    }
    let (g, _) = handles(shared);
    let Some(client) = client_of(&g, id)? else {
        return Ok(());
    };
    let (width, height) = (dialog.get_f64("width")?, dialog.get_f64("height")?);
    let [px, py, pw, ph] = frame_rect(shared, parent)?;
    let mut x = px + ((pw - width) / 2.0).floor();
    let mut y = py + ((ph - height) / 2.0).floor();
    if let Some(area) = client
        .output()?
        .map(|output| output.area())
        .transpose()?
        .flatten()
    {
        x = x.min(area.x + area.width - width).max(area.x);
        y = y.min(area.y + area.height - height).max(area.y);
    }
    if (dialog.get_f64("x")? - x).abs() < 0.5 && (dialog.get_f64("y")? - y).abs() < 0.5 {
        return Ok(());
    }
    client.set_floating_bounds_with(&LayoutRect {
        x,
        y,
        width,
        height,
    })?;
    client.set_x(x)?;
    client.set_y(y)?;
    Ok(())
}

/// `dialog` is attached to `parent`: the parent is dimmed, by a picture of its own if it had none.
fn acquire(shared: &Shared, host: &Host, dialog: NodeId, parent: &Window) -> gnoblin::Result<()> {
    if let Some(dim) = shared.borrow_mut().attach.dims.get_mut(&parent.id()) {
        dim.dialogs.push(dialog);
        return Ok(());
    }
    let node = host.create_node("buffer")?;
    node.set("name", "attached-dim")?;
    node.set("input_mode", "capture")?;
    node.set("opacity", 0.0)?;
    node.set_pixels(&Pixels {
        width: 1,
        height: 1,
        rows: &BLACK,
        damage: &[],
    })?;
    node.insert_into(parent, None)?;
    let parent_id = parent.id();
    let listener = {
        let shared = Rc::clone(shared);
        host.on_node_event(&node, move |host, event| -> gnoblin::Result<()> {
            if event.kind == "press" && event.button == BTN_LEFT {
                // A press on the dimmed parent is for its dialog, as a window with a modal dialog gives the keyboard to it.
                let dialog = shared
                    .borrow()
                    .attach
                    .dims
                    .get(&parent_id)
                    .and_then(|dim| dim.dialogs.last().copied());
                if let Some(dialog) = dialog {
                    host.window(dialog)?.focus()?;
                }
            }
            Ok(())
        })?
    };
    shared.borrow_mut().attach.dims.insert(
        parent_id,
        Dim {
            node,
            dialogs: vec![dialog],
            listening: vec![listener],
        },
    );
    fit(shared, parent)?;
    if let Some(dim) = shared.borrow().attach.dims.get(&parent_id) {
        dim.node.set_animated("opacity", DIM_OPACITY, DIM_SECONDS)?;
    }
    Ok(())
}

/// Makes the dim over `parent` as big as its frame.
fn fit(shared: &Shared, parent: &Window) -> gnoblin::Result<()> {
    let [_, _, width, height] = frame_rect(shared, parent)?;
    let inset = height - parent.get_f64("height")?;
    let guard = shared.borrow();
    let Some(dim) = guard.attach.dims.get(&parent.id()) else {
        return Ok(());
    };
    dim.node.set("x", 0.0)?;
    dim.node.set("y", -inset)?;
    dim.node.set("width", width)?;
    dim.node.set("height", height)?;
    Ok(())
}

/// `dialog` is no longer attached to `parent`: the parent keeps its dim while another dialog is attached, and fades it out when it
/// was the last.
fn release(shared: &Shared, host: &Host, dialog: NodeId, parent: NodeId) {
    let mut frames = shared.borrow_mut();
    frames.attach.dialogs.remove(&dialog);
    let Some(dim) = frames.attach.dims.get_mut(&parent) else {
        return;
    };
    dim.dialogs.retain(|held| *held != dialog);
    if !dim.dialogs.is_empty() {
        return;
    }
    let Some(dim) = frames.attach.dims.remove(&parent) else {
        return;
    };
    drop(frames);
    let _ = dim
        .node
        .set_animated("opacity", 0.0, f64::from(UNDIM_MS) / 1000.0);
    let node = dim.node.clone();
    let listening = dim.listening;
    let _ = host.after(UNDIM_MS, move |_| -> gnoblin::Result<()> {
        for subscription in listening {
            let _ = subscription.unsubscribe();
        }
        let _ = node.destroy();
        Ok(())
    });
}

/// Takes a dim away at once.
fn end(dim: Dim) {
    for subscription in dim.listening {
        let _ = subscription.unsubscribe();
    }
    let _ = dim.node.destroy();
}

/// The plugin stops: every dim goes.
pub fn retire(shared: &Shared) {
    let dims: Vec<Dim> = {
        let mut frames = shared.borrow_mut();
        frames.attach.dialogs.clear();
        frames.attach.dims.drain().map(|(_, dim)| dim).collect()
    };
    for dim in dims {
        end(dim);
    }
}
