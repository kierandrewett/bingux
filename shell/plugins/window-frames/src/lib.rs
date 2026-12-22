//! `window-frames`: the titlebar and resize handles of every window the compositor frames, drawn with bingux-ui, as one native
//! Gnoblin plugin (`design/surfaces/window-frames.md`).
//!
//! A window whose frame the compositor leaves to a plugin (`decoration` `server`) gets the frame bar of bingux-ui
//! ([`bingux_ui::shell::FrameBar`]): the look of the titlebar a bingux-ui window draws for itself, in the desktop's colour scheme,
//! at the output's scale. A window whose node carries the tag `frameless` stays bare (the bundled `window-rules` sets it for a
//! rule's `decoration "none"`).
//!
//! - A press on the bar moves the window (std `WindowState.begin_frame_move`); a double, middle or right click does what std's
//!   `WindowState.titlebar_double_click`, `titlebar_middle_click` and `titlebar_right_click` say (the bundled `window-state`
//!   plugin sets them from its block of `config.kdl`).
//! - The buttons minimise, maximise (on a maximised window, restore: its node's `label` is then `window-restore-symbolic`) and
//!   close; close fades the window out over 180 ms, then asks it to close, and fades it back in when it is still there 1.5 s later
//!   (a client that asks "save changes?"). A button shows the pointer over it and held on it.
//! - The eight handles round the window start a resize (std `WindowState.begin_frame_resize`). They reach outside the window and
//!   give way to windows (`yield_to_windows`): over another window's content or frame a press is that window's, and only over the
//!   desktop, a wallpaper or a panel does it start a resize.
//! - The room the bar takes above the window is std's `ClientState.inset`: the bar and the hairline under it, 49 logical pixels.
//! - A window that does not have the keyboard is drawn with its title and glyphs in the muted ink.
//!
//! **Nodes.** Under each window: a `buffer` node named `titlebar` for the bar (its `label` is the window's title and its picture
//! the fill, one pixel wide and stretched over the bar), a `buffer` named `title` and three named `window-button` (each `label` is
//! its glyph's icon name, and its `tags` say `hover` and `pressed`) on the bar, and eight `node`s named `resize-handle`.
//!
//! **Pictures.** The plugin draws nothing itself ([`painter`]): each part is a [`bingux_ui::shell::FramePart`] drawn once for its
//! look and shared by every window that shows it. A resize, a hover seen before and a title another window has paint nothing.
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

pub mod config;
pub mod frame;
pub mod gesture;
pub mod input;
pub mod model;
pub mod painter;
pub mod turns;

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

use bingux_shell_host::{GnoblinStage, Shell, follow};
use bingux_ui::embed::Appearance;
use bingux_ui::shell::FrameMetrics;
use gnoblin::stdlib::ObjectsStdExt;
use gnoblin::tree::{Node, NodeId};
use gnoblin::{Gnoblin, Host, LogLevel, Val};

use crate::frame::{FOLLOWED, Frames, Shared, forget, sync, write_inset};
use crate::painter::Painter;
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

/// Makes the painter and the frames' state and listens to the windows.
fn install(g: &Gnoblin, shell: &mut Shell<GnoblinStage>) -> gnoblin::Result<()> {
    let host = g.host().clone();
    let (settings, problems) = config::read(&g.config()?);
    for problem in &problems {
        g.report_config(problem);
    }
    let log = host.clone();
    let turns = Rc::new(Turns::from_env(Box::new(move |warn, line| {
        log.log_at(if warn { LogLevel::Warn } else { LogLevel::Info }, line);
    })));
    let metrics = FrameMetrics::desktop();
    let mut painter = Painter::new(follow::overlay(Appearance::default()));
    // The root, the fonts and the icons are made now, when the plugin loads, and not in the callback that shows the first frame.
    painter.warm(&metrics);
    let shared: Shared = Rc::new(std::cell::RefCell::new(Frames {
        g: g.clone(),
        std: g.objects()?.std()?,
        painter,
        frames: HashMap::new(),
        metrics,
        reach: settings.resize_reach,
        turns,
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
        host.on_node_destroyed("window", move |_, node| forget(&shared, node.id()))?;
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
        // The desktop's colour scheme and accent are read off the plugin thread; the host wakes the turn that takes them.
        let shared = Rc::clone(&shared);
        let g = g.clone();
        let seen = Cell::new(0);
        shell.on_wake(move || restyle(&shared, &g, &seen));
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
            g.log(&format!(
                "window-frames: a frame's handles were not moved: {error}"
            ));
        }
    }
}

/// The desktop's appearance changed: every picture is drawn again with the colour scheme and accent it says now.
fn restyle(shared: &Shared, g: &Gnoblin, seen: &Cell<u64>) {
    let Some((generation, live)) = follow::since(seen.get()) else {
        return;
    };
    seen.set(generation);
    let ids: Vec<NodeId> = {
        let mut frames = shared.borrow_mut();
        let mut next = frames.painter.appearance().clone();
        next.scheme = live.scheme;
        next.accent = live.accent;
        if !frames.painter.set_appearance(next) {
            return;
        }
        for frame in frames.frames.values_mut() {
            frame.model.forget_pictures();
        }
        frames.frames.keys().copied().collect()
    };
    for id in ids {
        if let Err(error) = sync(shared, g.host(), id) {
            g.log(&format!(
                "window-frames: a frame was not drawn again: {error}"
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
