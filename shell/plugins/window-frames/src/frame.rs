//! A window's frame in the compositor's tree: its bar, mounted by the shell host, its handles, and applying what the
//! [model](crate::model) asks of them.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use bingux_shell_host::Say;
use bingux_shell_host::stage::Val as StageVal;
use bingux_shell_host::{Handle as HostHandle, MountId, MountSpec, Nid};
use bingux_ui::embed::Appearance;
use gnoblin::stdlib::prelude::*;
use gnoblin::stdlib::{ClientState, FrameInset};
use gnoblin::tree::{Node, NodeId, Value, Window};
use gnoblin::{Client, Gnoblin, Host, Subscription};

use crate::attach::{self, Attach};
use crate::bar::Bar;
use crate::gesture::{Bar as Gesture, Closing};
use crate::history::{History, Seen, now_ms};
use crate::input::{self, FrameSink};
use crate::model::{Facts, FrameModel, Handle, Part, Prop, Update, Write};
use crate::turns::Turns;

/// The tag that asks for a window to have no frame.
pub const FRAMELESS_TAG: &str = "frameless";

/// The window properties a frame follows.
pub const FOLLOWED: [&str; 14] = [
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
    // What attaches a modal dialog to its parent and keeps it there (`attach`).
    "x",
    "y",
    "kind",
    "parent_window",
];

/// One window's frame.
pub struct WindowFrame {
    /// The plugin's side of the bar's root.
    pub bar: Bar,
    /// The bar's content as the shell host has it mounted.
    pub mount: MountId,
    /// The bar's node, once the host has made it.
    pub node: Rc<Cell<Option<Nid>>>,
    /// Properties of the bar's node written before the node existed, written when it does.
    pub pending: Rc<RefCell<Vec<(&'static str, Prop)>>>,
    /// The resize handles, in the order of [`Handle::ALL`].
    pub handles: Vec<Node>,
    pub model: FrameModel,
    pub gesture: Gesture,
    /// The states the window went through, for `window-frames::history`.
    pub history: History,
    /// Where the primary button last went down on the bar, in the bar's coordinates.
    pub pressed_at: (f64, f64),
    pub closing: Closing,
    pub listening: Vec<Subscription>,
}

impl WindowFrame {
    fn handle_node(&self, at: usize) -> &Node {
        &self.handles[at]
    }

    /// Where the compositor has put `handle` in the window's coordinates: its node's own `x` and `y`, which it works out from the
    /// size the window shows (`pin`, `pin_offset`).
    pub fn handle_place(&self, handle: Handle) -> gnoblin::Result<(f64, f64)> {
        let Some((_, node)) = Handle::ALL
            .iter()
            .zip(&self.handles)
            .find(|(each, _)| **each == handle)
        else {
            return Ok((0.0, 0.0));
        };
        Ok((node.get_f64("x")?, node.get_f64("y")?))
    }
}

/// Every frame of the plugin, by window.
pub struct Frames {
    pub g: Gnoblin,
    pub std: gnoblin::stdlib::Objects,
    pub host: HostHandle,
    pub frames: HashMap<NodeId, WindowFrame>,
    /// How far the handles reach outside a window, from the block of `config.kdl`.
    pub reach: f64,
    pub turns: Rc<Turns>,
    /// The modal dialogs attached to their parents, and the dims over those.
    pub attach: Attach,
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
            attach::gone(shared, host, id);
            return Ok(());
        };
        // A modal dialog is part of its parent's window: it is placed on it, and has no frame of its own.
        let parent = attach::parent_of(host, &window)?;
        attach::track(shared, host, id, parent.as_ref())?;
        if !window.is_alive()
            || window.decoration()? != "server"
            || frameless(&window)
            || parent.is_some()
        {
            if shared.borrow().frames.contains_key(&id) {
                forget(shared, id);
                write_inset(shared, id, 0.0)?;
            }
            return attach::follow(shared, host, id);
        }
        if !shared.borrow().frames.contains_key(&id) {
            let frame = build(shared, host, &window)?;
            shared.borrow_mut().frames.insert(id, frame);
        }
        place(shared, host, &window)?;
        attach::follow(shared, host, id)
    })
}

/// Makes the bar's root and mounts it under the window, makes the handles, and listens to their input. The bar's own input goes
/// through its root, by the sink.
fn build(shared: &Shared, host: &Host, window: &Window) -> gnoblin::Result<WindowFrame> {
    let id = window.id();
    let handle = shared.borrow().host.clone();
    let sink = Rc::new(FrameSink::new(Rc::downgrade(shared), host.clone(), id));
    let (bar, content) = Bar::new(
        &window.title()?,
        window.get_f64("width")? as f32,
        sink,
        handle.caps(),
        Appearance::default(),
    );
    let chrome = f64::from(bar.chrome());
    let node = Rc::new(Cell::new(None));
    let pending: Rc<RefCell<Vec<(&'static str, Prop)>>> = Rc::default();
    let mut spec = MountSpec::new("titlebar", Nid(id.0), (window.get_f64("width")?, chrome));
    // The bar is a frame node from the start: it sits above the window's content, never over it. Its top is the model's to write
    // (`Part::Bar`): the chrome may not be known yet. It keeps to the window's left and right edges, so the compositor makes it as
    // wide as the window in every frame, and its picture is laid out for its width, so a window's new size waits for the picture
    // of that size (`pin`, `repaint_on_resize`).
    spec.set = vec![
        ("placement", StageVal::from("frame")),
        (
            "pin",
            StageVal::Texts(vec!["left".to_owned(), "right".to_owned()]),
        ),
        ("pin_offset", StageVal::List(vec![0.0; 4])),
        ("repaint_on_resize", StageVal::Bool(true)),
    ];
    {
        let (node, pending, host) = (Rc::clone(&node), Rc::clone(&pending), host.clone());
        spec.on_node = Some(Rc::new(move |made| {
            node.set(Some(made));
            for (key, value) in pending.borrow_mut().drain(..) {
                if let Err(error) = write(&host.node(NodeId(made.0)), key, &value) {
                    host.note(&format!(
                        "window-frames: the bar's {key} was not written: {error}"
                    ));
                }
            }
        }));
    }
    let mount = handle.mount(spec, content);
    let mut listening = Vec::new();
    let mut handles = Vec::new();
    for which in Handle::ALL {
        let made = host.create_node("node")?;
        made.set("name", "resize-handle")?;
        made.set("input_mode", "capture")?;
        // The handle is a child of its window, so by stacking it lies over the windows behind that window and under the windows in
        // front of it. It must not give way to windows (`yield_to_windows`): that hands it to any window under it, and a window
        // behind is under it.
        made.insert_into(window, None)?;
        let shared = Rc::clone(shared);
        listening.push(host.on_node_event(&made, move |host, event| {
            let turns = Rc::clone(&shared.borrow().turns);
            turns.run("handle", || {
                input::on_handle(&shared, host, id, which, event)
            })
        })?);
        handles.push(made);
    }
    Ok(WindowFrame {
        bar,
        mount,
        node,
        pending,
        handles,
        model: FrameModel::new(),
        gesture: Gesture::new(),
        history: History::default(),
        pressed_at: (0.0, 0.0),
        closing: Closing::default(),
        listening,
    })
}

/// Takes the frame of the window `id` away.
pub fn forget(shared: &Shared, id: NodeId) {
    let (frame, handle) = {
        let mut frames = shared.borrow_mut();
        let Some(frame) = frames.frames.remove(&id) else {
            return;
        };
        (frame, frames.host.clone())
    };
    for subscription in frame.listening {
        // A subscription of a node that went with its window is already gone.
        let _ = subscription.unsubscribe();
    }
    // The nodes go with their window when it is destroyed; a frame taken from a live window is destroyed here.
    for node in frame.handles {
        let _ = node.destroy();
    }
    handle.unmount(frame.mount);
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

/// Places the frame's nodes from the window's size and state, and tells the bar's root what it cannot know of the window (its
/// title, whether it has the keyboard, whether it fills the output). Only what changed is written.
pub fn place(shared: &Shared, host: &Host, window: &Window) -> gnoblin::Result<()> {
    let id = window.id();
    let title = window.title()?;
    let (focused, maximised) = (window.is_focused()?, window.is_maximised()?);
    let width = window.get_f64("width")?;
    let height = window.get_f64("height")?;
    let (fullscreen, tiled) = (window.is_fullscreen()?, window.is_tiled()?);
    let minimised = window.is_minimised()?;
    let mut guard = shared.borrow_mut();
    let frames = &mut *guard;
    let Some(frame) = frames.frames.get_mut(&id) else {
        return Ok(());
    };
    let changed = [
        frame.bar.set_title(&title),
        frame.bar.set_active(focused),
        frame.bar.set_maximised(maximised || fullscreen),
    ];
    if changed.iter().any(|changed| *changed)
        && let Some(node) = frame.node.get()
    {
        frames.host.repaint(node);
    }
    let facts = Facts {
        width,
        height,
        fullscreen,
        maximised,
        tiled,
        reach: frames.reach,
        chrome: f64::from(frame.bar.chrome()),
    };
    frame.history.note(
        now_ms(),
        Seen {
            width,
            height,
            maximised,
            minimised,
        },
    );
    let update = frame.model.update(&facts);
    apply(frame, &frames.host, host, &update)?;
    drop(guard);
    match update.inset {
        Some(top) => write_inset(shared, id, top),
        None => Ok(()),
    }
}

/// Writes the properties an update names and gives the bar the size it asks for.
fn apply(
    frame: &WindowFrame,
    handle: &HostHandle,
    host: &Host,
    update: &Update,
) -> gnoblin::Result<()> {
    for Write { part, key, value } in &update.writes {
        match (part, value) {
            (Part::Handle(at), Prop::Num(number)) => frame.handle_node(*at).set(key, *number)?,
            (Part::Handle(at), Prop::Bool(flag)) => frame.handle_node(*at).set(key, *flag)?,
            (Part::Handle(at), Prop::List(list)) => {
                frame.handle_node(*at).set(key, list.clone())?
            }
            (Part::Handle(at), Prop::Texts(texts)) => frame
                .handle_node(*at)
                .set(key, Value::Texts(texts.clone()))?,
            (Part::Bar, value) => match frame.node.get() {
                Some(node) => write(&host.node(NodeId(node.0)), key, value)?,
                None => frame.pending.borrow_mut().push((key, value.clone())),
            },
        }
    }
    if let Some(size) = update.bar {
        handle.resize_mount(frame.mount, size);
    }
    Ok(())
}

/// Writes `value` to the property `key` of `node`.
fn write(node: &Node, key: &str, value: &Prop) -> gnoblin::Result<()> {
    match value {
        Prop::Num(number) => node.set(key, *number)?,
        Prop::Bool(flag) => node.set(key, *flag)?,
        Prop::List(list) => node.set(key, list.clone())?,
        Prop::Texts(texts) => node.set(key, Value::Texts(texts.clone()))?,
    }
    Ok(())
}

/// What the frames are, read back from the tree: for each window its bar, buttons and handles as the compositor and the bar's
/// layout hold them. The export `window-frames::status` answers it, so that a session test can ask where a button is and what it
/// is labelled without finding it in a picture.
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
            let bar = frame.node.get().map(|node| host.node(NodeId(node.0)));
            serde_json::json!({
                "window": id.0,
                // The window's application id, which `gnoblinctl window list` shows too: how a test or a user finds a frame's window
                // (the node's own id is not the `id` that list shows).
                "app_id": window.as_ref().and_then(|window| window.get_text("app_id").ok()),
                "title": frame.bar.title(),
                "content": window.as_ref().map(|window| serde_json::json!({
                    "x": number(window, "x"),
                    "y": number(window, "y"),
                    "width": number(window, "width"),
                    "height": number(window, "height"),
                    "opacity": number(window, "opacity"),
                })),
                "maximised": window.as_ref().and_then(|window| window.get_bool("maximised").ok()),
                "minimised": window.as_ref().and_then(|window| window.get_bool("minimised").ok()),
                "scale": bar.as_ref().and_then(|bar| number(bar, "buffer_scale")),
                "chrome": frame.bar.chrome(),
                "bar": bar.as_ref().map(place),
                "buttons": frame.bar.buttons().into_iter().map(|button| serde_json::json!({
                    "x": button.rect[0],
                    "y": button.rect[1],
                    "width": button.rect[2],
                    "height": button.rect[3],
                    "label": button.label,
                })).collect::<Vec<_>>(),
                "handles": frame.handles.iter().map(place).collect::<Vec<_>>(),
                "closing": frame.closing == Closing::Fading,
            })
        })
        .collect();
    // Every window the compositor has, framed or not: who draws its frame as the compositor negotiated it, what kind of window it
    // is, and whether this plugin attached it to a parent (and dimmed the parent). A test reads here which windows got a frame and
    // why the others did not.
    let all: Vec<_> = host
        .windows()
        .unwrap_or_default()
        .iter()
        .map(|window| {
            let text = |key: &str| window.get_text(key).ok();
            serde_json::json!({
                "window": window.id().0,
                "app_id": text("app_id"),
                "title": text("title"),
                "decoration": window.decoration().ok(),
                "decoration_wanted": window.decoration_wanted().ok(),
                "kind": window.kind().ok(),
                "parent": window
                    .parent_window()
                    .ok()
                    .flatten()
                    .and_then(|parent| parent.get_text("app_id").ok()),
                "xwayland": window.get_bool("xwayland").ok(),
                "framed": frames.frames.contains_key(&window.id()),
                "attached": frames.attach.parent_of(window.id()).is_some(),
                "dimmed": frames.attach.dimmed(window.id()),
                "x": number(window, "x"),
                "y": number(window, "y"),
                "width": number(window, "width"),
                "height": number(window, "height"),
            })
        })
        .collect();
    serde_json::json!({
        "frames": windows,
        "windows": all,
        "cursor": crate::seat(host).and_then(|seat| seat.get_text("cursor_shape").ok()).unwrap_or_default(),
    })
    .to_string()
}

/// What each frame's window went through, read back: one row for each framed window with the states its frame saw it in, oldest
/// first, each with the time it was first seen (`at`, milliseconds since the Unix epoch). The export `window-frames::history`
/// answers it, so that a session test reads every step of a motion after the motion has ended and not only the states a poll
/// happened to land on.
pub fn recorded(shared: &Shared, host: &Host) -> String {
    let frames = shared.borrow();
    let mut windows: Vec<_> = frames.frames.iter().collect();
    windows.sort_by_key(|(id, _)| id.0);
    let windows: Vec<_> = windows
        .into_iter()
        .map(|(id, frame)| {
            serde_json::json!({
                "window": id.0,
                "app_id": host.window(*id).ok().and_then(|window| window.get_text("app_id").ok()),
                "states": frame.history.states().map(|(at, seen)| serde_json::json!({
                    "at": at,
                    "width": seen.width,
                    "height": seen.height,
                    "maximised": seen.maximised,
                    "minimised": seen.minimised,
                })).collect::<Vec<_>>(),
            })
        })
        .collect();
    serde_json::json!({ "frames": windows }).to_string()
}
