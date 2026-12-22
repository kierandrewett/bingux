//! A window's frame in the compositor's tree: its nodes, and applying what the [model](crate::model) asks of them.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use bingux_ui::shell::FrameMetrics;
use gnoblin::stdlib::prelude::*;
use gnoblin::stdlib::{ClientState, FrameInset};
use gnoblin::tree::{Node, NodeId, Pixels, Value, Window};
use gnoblin::{Client, Gnoblin, Host, Subscription};

use crate::gesture::{Bar, Closing};
use crate::input;
use crate::model::{Facts, FrameModel, Handle, Part, Prop, Update, Write};
use crate::painter::Painter;
use crate::turns::Turns;

/// The tag that asks for a window to have no frame.
pub const FRAMELESS_TAG: &str = "frameless";

/// The window properties a frame follows.
pub const FOLLOWED: [&str; 10] = [
    "title",
    "focused",
    "fullscreen",
    "maximised",
    "tiled",
    "width",
    "height",
    "decoration",
    "minimised",
    "tags",
];

/// One window's frame.
pub struct WindowFrame {
    /// The bar: its picture is the fill, stretched over it.
    pub bar: Node,
    /// The title, on the bar, as wide as it shows.
    pub title: Node,
    /// The window buttons on the bar, in the order of [`bingux_ui::shell::FrameButton::ALL`].
    pub buttons: Vec<Node>,
    /// The resize handles, in the order of [`Handle::ALL`].
    pub handles: Vec<Node>,
    pub model: FrameModel,
    pub gesture: Bar,
    pub closing: Closing,
    pub listening: Vec<Subscription>,
}

impl WindowFrame {
    fn node(&self, part: Part) -> &Node {
        match part {
            Part::Bar => &self.bar,
            Part::Title => &self.title,
            Part::Button(at) => &self.buttons[at],
            Part::Handle(at) => &self.handles[at],
        }
    }
}

/// Every frame of the plugin, by window.
pub struct Frames {
    pub g: Gnoblin,
    pub std: gnoblin::stdlib::Objects,
    pub painter: Painter,
    pub frames: HashMap<NodeId, WindowFrame>,
    pub metrics: FrameMetrics,
    /// How far the handles reach outside a window, from the block of `config.kdl`.
    pub reach: f64,
    pub turns: Rc<Turns>,
}

pub type Shared = Rc<RefCell<Frames>>;

/// The root of the model and the std library's classes.
pub fn handles(shared: &Shared) -> (Gnoblin, gnoblin::stdlib::Objects) {
    let frames = shared.borrow();
    (frames.g.clone(), frames.std.clone())
}

/// Whether the window's node carries [`FRAMELESS_TAG`].
fn frameless(window: &Window) -> bool {
    matches!(window.get("tags"), Ok(Value::Texts(tags)) if tags.iter().any(|tag| tag == FRAMELESS_TAG))
}

/// The model's client of the window `id`: the std library's window calls take it.
pub fn client_of(g: &Gnoblin, id: NodeId) -> gnoblin::Result<Option<Client>> {
    let clients = g.clients()?;
    let want = id.0.to_string();
    for at in 0..clients.length()? {
        if let Some(client) = clients.at(at as i64)?
            && client.id()? == want
        {
            return Ok(Some(client));
        }
    }
    Ok(None)
}

/// Brings the frame of the window `id` up to date: makes it, places it, draws it, or takes it away.
pub fn sync(shared: &Shared, host: &Host, id: NodeId) -> gnoblin::Result<()> {
    let turns = Rc::clone(&shared.borrow().turns);
    turns.run("sync", || {
        let Ok(window) = host.window(id) else {
            forget(shared, id);
            return Ok(());
        };
        if !window.is_alive() || window.decoration()? != "server" || frameless(&window) {
            if shared.borrow().frames.contains_key(&id) {
                forget(shared, id);
                write_inset(shared, id, 0.0)?;
            }
            return Ok(());
        }
        if !shared.borrow().frames.contains_key(&id) {
            let frame = build(shared, host, &window)?;
            shared.borrow_mut().frames.insert(id, frame);
        }
        place(shared, &window)
    })
}

/// Makes the nodes of a frame and listens to their input. What never changes with the window's size is written with the first
/// update.
fn build(shared: &Shared, host: &Host, window: &Window) -> gnoblin::Result<WindowFrame> {
    let id = window.id();
    let bar = host.create_node("buffer")?;
    bar.set("name", "titlebar")?;
    // The bar is a frame node from the start: it sits above the window's content, never over it.
    bar.set("placement", "frame")?;
    bar.insert_into(window, None)?;
    let mut listening = Vec::new();
    {
        let shared = Rc::clone(shared);
        listening.push(host.on_node_event(&bar, move |host, event| {
            let turns = Rc::clone(&shared.borrow().turns);
            turns.run("bar", || input::on_bar(&shared, host, id, event))
        })?);
    }
    {
        let shared = Rc::clone(shared);
        listening.push(
            host.on_property_changed(&bar, "buffer_scale", move |host, _, _| {
                let turns = Rc::clone(&shared.borrow().turns);
                turns.run("scale", || place(&shared, &host.window(id)?))
            })?,
        );
    }
    // The title takes no input, so a press on it is a press on the bar.
    let title = host.create_node("buffer")?;
    title.set("name", "title")?;
    title.insert_into(&bar, None)?;
    let mut buttons = Vec::new();
    for button in bingux_ui::shell::FrameButton::ALL {
        let node = host.create_node("buffer")?;
        node.set("name", "window-button")?;
        node.insert_into(&bar, None)?;
        let shared = Rc::clone(shared);
        listening.push(host.on_node_event(&node, move |host, event| {
            let turns = Rc::clone(&shared.borrow().turns);
            turns.run("button", || {
                input::on_button(&shared, host, id, button, event)
            })
        })?);
        buttons.push(node);
    }
    let mut handles = Vec::new();
    for handle in Handle::ALL {
        let node = host.create_node("node")?;
        node.set("name", "resize-handle")?;
        node.set("input_mode", "capture")?;
        // The handle lies outside the window, over whatever is beside it: it gives way to any window there.
        node.set("yield_to_windows", true)?;
        node.insert_into(window, None)?;
        let shared = Rc::clone(shared);
        listening.push(host.on_node_event(&node, move |host, event| {
            let turns = Rc::clone(&shared.borrow().turns);
            turns.run("handle", || {
                input::on_handle(&shared, host, id, handle, event)
            })
        })?);
        handles.push(node);
    }
    Ok(WindowFrame {
        bar,
        title,
        buttons,
        handles,
        model: FrameModel::new(),
        gesture: Bar::new(),
        closing: Closing::default(),
        listening,
    })
}

/// Takes the frame of the window `id` away.
pub fn forget(shared: &Shared, id: NodeId) {
    let Some(frame) = shared.borrow_mut().frames.remove(&id) else {
        return;
    };
    for subscription in frame.listening {
        // A subscription of a node that went with its window is already gone.
        let _ = subscription.unsubscribe();
    }
    // The nodes go with their window when it is destroyed; a frame taken from a live window is destroyed here.
    for node in frame.handles {
        let _ = node.destroy();
    }
    for node in frame.buttons {
        let _ = node.destroy();
    }
    let _ = frame.title.destroy();
    let _ = frame.bar.destroy();
}

/// Tells the window's layout how much room the frame takes above it.
pub fn write_inset(shared: &Shared, id: NodeId, top: f64) -> gnoblin::Result<()> {
    let (g, std) = handles(shared);
    let Some(client) = client_of(&g, id)? else {
        return Ok(());
    };
    ClientState::of(&std, &client)?.set_inset(&FrameInset {
        top,
        right: 0.0,
        bottom: 0.0,
        left: 0.0,
    })?;
    Ok(())
}

/// Places the frame's nodes from the window's size and state, and puts on them the pictures that changed (a resize paints none:
/// see [`crate::model`]). Only what changed is written.
pub fn place(shared: &Shared, window: &Window) -> gnoblin::Result<()> {
    let id = window.id();
    let title = window.title()?;
    let width = window.get_f64("width")?;
    let height = window.get_f64("height")?;
    let facts_of = |scale: f64, reach: f64| -> gnoblin::Result<Facts> {
        Ok(Facts {
            title: title.clone(),
            width,
            height,
            focused: window.is_focused()?,
            maximised: window.is_maximised()?,
            fullscreen: window.is_fullscreen()?,
            tiled: window.is_tiled()?,
            scale,
            reach,
        })
    };
    let mut guard = shared.borrow_mut();
    let frames = &mut *guard;
    let Some(frame) = frames.frames.get_mut(&id) else {
        return Ok(());
    };
    let scale = frame.bar.get_f64("buffer_scale").unwrap_or(1.0).max(1.0);
    let facts = facts_of(scale, frames.reach)?;
    let metrics = frames.metrics;
    let update = frame
        .model
        .update(&facts, &metrics, |title| metrics.title_width(title));
    apply(frame, &mut frames.painter, &frames.turns, &update)?;
    drop(guard);
    match update.inset {
        Some(top) => write_inset(shared, id, top),
        None => Ok(()),
    }
}

/// Writes the properties and puts the pictures an update names on the frame's nodes.
fn apply(
    frame: &WindowFrame,
    painter: &mut Painter,
    turns: &Turns,
    update: &Update,
) -> gnoblin::Result<()> {
    for Write { part, key, value } in &update.writes {
        let node = frame.node(*part);
        match value {
            Prop::Num(number) => node.set(key, *number)?,
            Prop::Bool(flag) => node.set(key, *flag)?,
            Prop::Text(text) => node.set(key, text.as_str())?,
            Prop::Texts(texts) => node.set(key, Value::Texts(texts.clone()))?,
        }
    }
    for (part, want) in &update.pictures {
        let before = painter.stats().painted;
        let picture = painter.picture(&want.part, want.size, want.scale);
        if painter.stats().painted > before {
            turns.painted();
        }
        let pixels = u64::from(picture.width) * u64::from(picture.height);
        turns.write(pixels, || {
            frame.node(*part).set_pixels(&Pixels {
                width: picture.width,
                height: picture.height,
                rows: &picture.rows,
                damage: &[],
            })
        })?;
    }
    Ok(())
}

/// What the frames are, read back from the tree: for each window its bar, title, buttons and handles as the compositor holds them.
/// The export `window-frames::status` answers it, so that a session test can ask where a button is and what it is labelled without
/// finding it in a picture.
pub fn status(shared: &Shared, host: &Host) -> String {
    let frames = shared.borrow();
    let number = |node: &Node, key: &str| node.get_f64(key).ok();
    let place = |node: &Node| {
        serde_json::json!({
            "x": number(node, "x"),
            "y": number(node, "y"),
            "width": number(node, "width"),
            "height": number(node, "height"),
            "visible": node.get_bool("visible").ok(),
        })
    };
    let mut windows: Vec<_> = frames.frames.iter().collect();
    windows.sort_by_key(|(id, _)| id.0);
    let windows: Vec<_> = windows
        .into_iter()
        .map(|(id, frame)| {
            let window = host.window(*id).ok();
            serde_json::json!({
                "window": id.0,
                // The window's application id, which `gnoblinctl window list` shows too: how a test or a user finds a frame's window
                // (the node's own id is not the `id` that list shows).
                "app_id": window.as_ref().and_then(|window| window.get_text("app_id").ok()),
                "title": frame.bar.get_text("label").ok(),
                "content": window.as_ref().map(|window| serde_json::json!({
                    "x": number(window, "x"),
                    "y": number(window, "y"),
                    "width": number(window, "width"),
                    "height": number(window, "height"),
                    "opacity": number(window, "opacity"),
                })),
                "maximised": window.as_ref().and_then(|window| window.get_bool("maximised").ok()),
                "minimised": window.as_ref().and_then(|window| window.get_bool("minimised").ok()),
                "scale": number(&frame.bar, "buffer_scale"),
                "bar": place(&frame.bar),
                "title_node": place(&frame.title),
                "buttons": frame.buttons.iter().map(|button| {
                    let mut place = place(button);
                    place["label"] = serde_json::json!(button.get_text("label").ok());
                    place["tags"] = match button.get("tags") {
                        Ok(Value::Texts(tags)) => serde_json::json!(tags),
                        _ => serde_json::json!([]),
                    };
                    place
                }).collect::<Vec<_>>(),
                "handles": frame.handles.iter().map(place).collect::<Vec<_>>(),
                "closing": frame.closing == Closing::Fading,
            })
        })
        .collect();
    let stats = frames.painter.stats();
    serde_json::json!({
        "frames": windows,
        "painter": { "painted": stats.painted, "reused": stats.reused },
        "cursor": crate::seat(host).and_then(|seat| seat.get_text("cursor_shape").ok()).unwrap_or_default(),
    })
    .to_string()
}
