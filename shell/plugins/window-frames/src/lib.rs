//! `window-frames`: the titlebar and resize handles of every window the compositor frames, drawn with bingux-ui, as one native
//! Gnoblin plugin (`design/surfaces/window-frames.md`).
//!
//! A window whose frame the compositor leaves to a plugin (`decoration` `server`) gets the header bar of bingux-ui, live: one
//! bingux-ui root for the window, as wide as the window, that mounts `HeaderBar::new(title)` with `WindowControls` in a `Screen`
//! as an application mounts them for a title-only window ([`bar`]). Hover, press, focus and the dim of a window that does not have
//! the keyboard are those components' own. A window whose node carries the tag `frameless` stays bare (the bundled `window-rules`
//! sets it for a rule's `decoration "none"`).
//!
//! - A press on the bar moves the window (std `WindowState.begin_frame_move`); a double, middle or right click does what std's
//!   `WindowState.titlebar_double_click`, `titlebar_middle_click` and `titlebar_right_click` say (the bundled `window-state`
//!   plugin sets them from its block of `config.kdl`). The root says which press is on the bar and which click is which, as
//!   [`bingux_ui::embed::WindowRequest`]s; the gesture is [`gesture`]'s.
//! - The buttons minimise, maximise (on a maximised window, restore) and close; close fades the window out over 180 ms, then asks
//!   it to close, and fades it back in when it is still there 1.5 s later (a client that asks "save changes?").
//! - The eight handles round the window start a resize (std `WindowState.begin_frame_resize`). They reach outside the window and
//!   give way to windows (`yield_to_windows`): over another window's content or frame a press is that window's, and only over the
//!   desktop, a wallpaper or a panel does it start a resize.
//! - The room the bar takes above the window is std's `ClientState.inset`: the height the root's layout gave the header and the
//!   hairline under it. The plugin states no height.
//! - A window that does not have the keyboard has its title and glyphs dimmed, as any bingux-ui window does.
//!
//! **Nodes.** Under each window: a `buffer` node for the bar, which the shell host makes and paints (`placement` `frame`, `label`
//! the window's title), and eight `node`s named `resize-handle`.
//!
//! Its block of `config.kdl` sets how far the handles reach outside the window's edges (`resize-reach`, 20 logical pixels by
//! default); a saved change moves the handles of every frame (`g.on_config`). Gnoblin's own `window-frames` does the same job
//! and takes the same windows, so turn it off when this runs:
//!
//! ```kdl
//! window-frames false
//! bingux-window-frames {
//!     path "/path/to/libbingux_shell_window_frames.so"
//!     resize-reach 20
//! }
//! ```

pub mod attach;
pub mod bar;
pub mod config;
pub mod frame;
pub mod gesture;
pub mod history;
pub mod input;
pub mod model;
pub mod turns;

use std::collections::HashMap;
use std::rc::Rc;

use bingux_shell_host::Say;
use bingux_shell_host::{GnoblinStage, Shell};
use gnoblin::stdlib::ObjectsStdExt;
use gnoblin::tree::{Node, NodeId};
use gnoblin::{Gnoblin, Host, LogLevel, Val};

use crate::frame::{FOLLOWED, Frames, Shared, forget, sync, write_inset};
use crate::turns::Turns;

/// The name of the node each running generation keeps in the tree. Gnoblin's own `window-frames` keeps the same one: whichever
/// generation of whichever plugin retires last tells the seat that no plugin draws decorations, so a reload that turns one
/// frame plugin off and the other on never takes the other's declaration away.
const GENERATION_MARKER: &str = "window-frames-generation";

/// The plugin: draws the frames and listens to the compositor until the compositor stops the plugin.
///
/// # Errors
///
/// A subscription to the compositor was refused.
pub fn run(g: &Gnoblin) -> gnoblin::Result<()> {
    let g = g.clone();
    let setup = g.clone();
    let mut failed = None;
    bingux_shell_host::start(&setup, |shell| {
        failed = install(&g, shell).err();
    })?;
    failed.map_or(Ok(()), Err)
}

/// Makes the frames' state and listens to the windows.
fn install(g: &Gnoblin, shell: &mut Shell<GnoblinStage>) -> gnoblin::Result<()> {
    let host = g.host().clone();
    let (settings, problems) = config::read(&g.config()?);
    for problem in &problems {
        g.report_config(problem);
    }
    let log = host.clone();
    let turns = Rc::new(Turns::from_env(Box::new(move |warn, line| {
        log.say(if warn { LogLevel::Warn } else { LogLevel::Info }, line);
    })));
    let shared: Shared = Rc::new(std::cell::RefCell::new(Frames {
        g: g.clone(),
        std: g.objects()?.std()?,
        host: shell.handle(),
        frames: HashMap::new(),
        reach: settings.resize_reach,
        turns,
        attach: attach::Attach::default(),
    }));
    // The compositor asks clients for server-side decorations only while a plugin says it draws them. Each generation keeps a
    // marker node in the tree while it runs: a reload starts the new generation before the old one retires, so the old one
    // takes the declaration (and the room its frames left) back only when no other generation's marker is there.
    let marker = host.create_node("node")?;
    marker.set("name", GENERATION_MARKER)?;
    marker.insert_into(&host.root()?, None)?;
    if let Some(seat) = seat(&host) {
        seat.set("decorations_available", true)?;
    }
    {
        let shared = Rc::clone(&shared);
        host.on_shutdown(move |host| retire(&shared, host, &marker))?;
    }
    {
        let shared = Rc::clone(&shared);
        host.on_node_created("window", move |host, node| sync(&shared, host, node.id()))?;
    }
    {
        let shared = Rc::clone(&shared);
        host.on_node_destroyed("window", move |host, node| {
            forget(&shared, node.id());
            attach::gone(&shared, host, node.id());
        })?;
    }
    for property in FOLLOWED {
        let shared = Rc::clone(&shared);
        host.on_class_property_changed("window", property, move |host, node, _| {
            sync(&shared, host, node.id())
        })?;
    }
    {
        let shared = Rc::clone(&shared);
        g.on_config(move |g, block| reconfigure(&shared, g, block))?;
    }
    {
        // What the frames are, read back from the tree: for the session tests and for anyone who asks where a button is.
        let shared = Rc::clone(&shared);
        let reader = host.clone();
        host.export("window-frames::status", move |_| {
            Ok(Val::Text(frame::status(&shared, &reader)))
        })?;
    }
    {
        // What each window went through, in order: how a session test reads a motion after it has ended.
        let shared = Rc::clone(&shared);
        let reader = host.clone();
        host.export("window-frames::history", move |_| {
            Ok(Val::Text(frame::recorded(&shared, &reader)))
        })?;
    }
    for window in host.windows()? {
        sync(&shared, &host, window.id())?;
    }
    Ok(())
}

/// A saved block of `config.kdl`: its mistakes are reported, and a new reach moves every frame's handles.
fn reconfigure(shared: &Shared, g: &Gnoblin, block: &gnoblin::config::Block) {
    let (settings, problems) = config::read(block);
    for problem in &problems {
        g.report_config(problem);
    }
    let ids: Vec<NodeId> = {
        let mut frames = shared.borrow_mut();
        if frames.reach == settings.resize_reach {
            return;
        }
        frames.reach = settings.resize_reach;
        frames.frames.keys().copied().collect()
    };
    for id in ids {
        if let Err(error) = sync(shared, g.host(), id) {
            g.note(&format!(
                "window-frames: a frame's handles were not moved: {error}"
            ));
        }
    }
}

/// The tree's seat, the first child of the root of class `seat`.
pub(crate) fn seat(host: &Host) -> Option<Node> {
    host.root()
        .ok()?
        .children()
        .ok()?
        .into_iter()
        .find(|node| node.class_name().is_ok_and(|class| class == "seat"))
}

/// This generation retires: its frames go, and unless another generation runs, the seat is told no plugin draws decorations
/// and the windows get back the room their titlebars took.
fn retire(shared: &Shared, host: &Host, marker: &Node) {
    let others = host
        .root()
        .and_then(|root| root.children())
        .is_ok_and(|children| {
            children.iter().any(|node| {
                node.id() != marker.id()
                    && node
                        .get_text("name")
                        .is_ok_and(|name| name == GENERATION_MARKER)
            })
        });
    let _ = marker.destroy();
    attach::retire(shared);
    let ids: Vec<NodeId> = shared.borrow().frames.keys().copied().collect();
    for id in ids {
        forget(shared, id);
        if !others {
            // A window that went, or a model that refuses, is not an error of the retirement.
            let _ = write_inset(shared, id, 0.0);
        }
    }
    if !others && let Some(seat) = seat(host) {
        let _ = seat.set("decorations_available", false);
    }
}

/// The entry point Gnoblin calls when it loads the plugin: a native plugin, a library in the compositor's process.
#[gnoblin::main]
fn entry(g: &gnoblin::Gnoblin) -> gnoblin::Result<()> {
    run(g)
}
