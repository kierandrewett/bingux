//! `snap-zones`: snap assist of the Bingux shell, as one native Gnoblin plugin (`design/surfaces/snap-zones.md`).
//!
//! Drag a window by its titlebar (or with `Super`) and snap assist shows where a drop tiles it:
//!
//! - the corner marks of the work area, and a highlight on the place the pointer is on;
//! - the edges of the monitor: the left and right edge tile to a half, a corner to a quarter, the top edge maximises;
//! - a small bar below the top bar, which opens a card of layouts when the pointer comes to it: a drop on a tile of a miniature
//!   tiles the window to that tile of the work area;
//! - with Control held, the tiles of the last layout used cover the work area, and a drop tiles to the one the pointer is on.
//!
//! `Super+z` opens the same card for the focused window, to choose with the arrow keys, Tab and Return, or the pointer.
//!
//! Gnoblin tells the plugin of every move of a window (`window_state`'s `move_started`, `move_updated` and `move_ended`) and tiles the
//! window to a share of the work area (`client_state.snap_to_region`) with the motion of a maximise. Drops on an edge are this
//! plugin's, so Gnoblin's own `edge-tiling` is off:
//!
//! ```kdl
//! window-state {
//!     edge-tiling false
//! }
//! snap-zones {
//!     path "/path/to/libbingux_shell_snap_zones.so"
//!     inner-gap 8        // between two tiles, in logical pixels
//!     outer-gap 8        // between a tile and the edge of the work area
//!     key "Super+z"      // opens the card for the focused window
//! }
//! ```
//!
//! The layouts and the last one used are in `snapping.ini` of the shell's config directory ([`prefs`]).

pub mod layouts;
pub mod model;
pub mod prefs;
pub mod view;

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

use bingux_shell_host::{Caps, Handle, Say, Waker};
use gnoblin::stdlib::prelude::*;
use gnoblin::stdlib::{ClientState, LayoutRect, SnapRegion, WindowState};
use gnoblin::tree::PluginValue;
use gnoblin::{Client, Gnoblin, LogLevel};

use crate::layouts::{Gaps, Place, Rect};
use crate::model::{Choice, Model};
use crate::view::{Act, View};

/// The number the plugin's key observation has in the seat's number space of claims and observations.
const OBSERVE_ID: i64 = 0x534e_4150;
/// The default key of the card.
const KEY: &str = "Super+z";

/// Snap assist: the model of what the pointer is on, what shows it, and the window that is being moved.
pub struct Snap {
    g: Gnoblin,
    model: RefCell<Model>,
    view: RefCell<Option<View>>,
    waker: Waker,
    client: RefCell<Option<Client>>,
    control: Cell<bool>,
    saved: PathBuf,
}

impl Snap {
    /// The monitors with the work area of each.
    fn screens(&self) -> Vec<(Rect, Rect)> {
        let Ok(outputs) = self.g.host().outputs() else {
            return Vec::new();
        };
        outputs
            .iter()
            .filter(|output| output.get_bool("enabled").unwrap_or(true))
            .map(|output| {
                let monitor = Rect::new(
                    output.get_f64("x").unwrap_or(0.0),
                    output.get_f64("y").unwrap_or(0.0),
                    output.get_f64("width").unwrap_or(0.0),
                    output.get_f64("height").unwrap_or(0.0),
                );
                let area = output
                    .area()
                    .ok()
                    .filter(|area| area.len() == 4)
                    .map_or(monitor, |area| {
                        Rect::new(area[0], area[1], area[2], area[3])
                    });
                (monitor, area)
            })
            .collect()
    }

    /// The monitor the point is on and its work area, else the first.
    fn screen_at(&self, x: f64, y: f64) -> Option<(Rect, Rect)> {
        let screens = self.screens();
        screens
            .iter()
            .find(|(monitor, _)| monitor.contains(x, y))
            .or_else(|| screens.first())
            .copied()
    }

    fn show(&self) {
        if let Some(view) = self.view.borrow().as_ref() {
            view.show(&self.model.borrow());
        }
        self.waker.wake();
    }

    fn say(&self, text: &str) {
        self.g
            .host()
            .say(LogLevel::Warn, &format!("snap-zones: {text}"));
    }

    // ---- a move of a window --------------------------------------------------------------------------------------------------

    fn moving(&self, client: &Client, x: f64, y: f64) {
        let Some((monitor, area)) = self.screen_at(x, y) else {
            return;
        };
        *self.client.borrow_mut() = Some(client.clone());
        self.model
            .borrow_mut()
            .drag_to((x, y), monitor, area, self.control.get());
        self.show();
    }

    fn moved_to(&self, x: f64, y: f64) {
        if self.model.borrow().drag().is_none() {
            return;
        }
        let Some((monitor, area)) = self.screen_at(x, y) else {
            return;
        };
        self.model
            .borrow_mut()
            .drag_to((x, y), monitor, area, self.control.get());
        self.show();
    }

    /// The move ended where the pointer is: dropped, the place under it takes the window; cancelled, nothing does.
    fn ended(&self, x: f64, y: f64, dropped: bool) {
        self.moved_to(x, y);
        let choice = if dropped {
            self.model.borrow().choice()
        } else {
            None
        };
        self.model.borrow_mut().end_drag();
        self.show();
        let client = self.client.borrow_mut().take();
        if let (Some(choice), Some(client)) = (choice, client)
            && let Err(error) = self.apply(&client, &choice)
        {
            self.say(&format!("the window could not be tiled: {error}"));
        }
    }

    /// Tiles or maximises `client` as `choice` says, and remembers the layout.
    fn apply(&self, client: &Client, choice: &Choice) -> gnoblin::Result<()> {
        let std = self.g.objects()?.std()?;
        match &choice.place {
            Place::Maximise => {
                WindowState::get(&std)?.maximise(client)?;
            }
            Place::Tile(tile) => {
                let Gaps { inner, outer } = choice.gaps;
                let edge = |at_edge: bool| if at_edge { outer } else { inner / 2.0 };
                let width = tile.width.min(1.0 - tile.x);
                let height = tile.height.min(1.0 - tile.y);
                let region = SnapRegion {
                    x: tile.x,
                    y: tile.y,
                    width,
                    height,
                    left: edge(tile.x < 0.001),
                    top: edge(tile.y < 0.001),
                    right: edge(tile.x + width > 0.999),
                    bottom: edge(tile.y + height > 0.999),
                };
                let area = LayoutRect {
                    x: choice.area.x,
                    y: choice.area.y,
                    width: choice.area.width,
                    height: choice.area.height,
                };
                ClientState::of(&std, client)?.snap_to_region_with(&region, &area, true)?;
            }
        }
        if let Some(layout) = choice.layout {
            self.model.borrow_mut().set_active(layout);
            if let Err(error) = prefs::save_active(&self.saved, layout) {
                self.say(&format!("the layout used last was not saved: {error}"));
            }
        }
        Ok(())
    }

    // ---- the card, opened with the keyboard ----------------------------------------------------------------------------------

    fn open_card(&self) -> gnoblin::Result<()> {
        let Some(client) = self.g.input()?.primary()?.focused_client()? else {
            return Ok(());
        };
        // The monitor that holds the middle of the window.
        let (x, y) = (
            client.x()? + client.width()? / 2.0,
            client.y()? + client.height()? / 2.0,
        );
        let Some((monitor, area)) = self.screen_at(x, y) else {
            return Ok(());
        };
        *self.client.borrow_mut() = Some(client);
        self.model.borrow_mut().open_keyboard(monitor, area);
        self.show();
        Ok(())
    }

    fn close_card(&self) {
        self.model.borrow_mut().close_keyboard();
        self.client.borrow_mut().take();
        self.show();
    }

    /// What a key or the pointer meant at the card; `at` is where the pointer was in the card.
    fn act(&self, act: Act, at: (f64, f64)) {
        if self.model.borrow().keyboard().is_none() {
            return;
        }
        match act {
            Act::Next => self.model.borrow_mut().step_selection(1),
            Act::Previous => self.model.borrow_mut().step_selection(-1),
            Act::Hover | Act::Click => {
                let Some(origin) = self.view.borrow().as_ref().and_then(View::card_origin) else {
                    return;
                };
                let (x, y) = (origin.0 + at.0, origin.1 + at.1);
                let id = self
                    .model
                    .borrow()
                    .regions()
                    .into_iter()
                    .find(|region| region.hit.contains(x, y))
                    .map(|region| region.id);
                match id {
                    Some(id) => self.model.borrow_mut().select(&id),
                    // A click beside the tiles is no choice.
                    None if act == Act::Click => return,
                    None => {}
                }
            }
            Act::Choose => {}
        }
        if matches!(act, Act::Choose | Act::Click) {
            let choice = self.model.borrow().choice();
            let client = self.client.borrow().clone();
            self.close_card();
            if let (Some(choice), Some(client)) = (choice, client)
                && let Err(error) = self.apply(&client, &choice)
            {
                self.say(&format!("the window could not be tiled: {error}"));
            }
        } else {
            self.show();
        }
    }
}

/// A whole-number setting of the plugin's block, at least 0.
fn gap(block: &gnoblin::config::Block, name: &str, default: f64) -> f64 {
    block
        .get(name)
        .ok()
        .flatten()
        .and_then(|node| node.int().ok())
        .and_then(|number| u32::try_from(number).ok())
        .map_or(default, |number| f64::from(number.min(64)))
}

/// Starts snap assist.
///
/// # Errors
///
/// A subscription to the compositor was refused.
pub fn run(g: &Gnoblin) -> gnoblin::Result<()> {
    let block = g.config()?;
    let gaps = Gaps {
        inner: gap(&block, "inner-gap", 8.0),
        outer: gap(&block, "outer-gap", 8.0),
    };
    let key = block
        .get("key")
        .ok()
        .flatten()
        .and_then(|node| node.string().ok().map(str::to_owned))
        .unwrap_or_else(|| KEY.to_owned());
    let saved = prefs::path();
    let loaded = prefs::load(&saved);
    let setup = g.clone();
    let g = g.clone();
    bingux_shell_host::start(&setup, move |shell| {
        let handle: Handle = shell.handle();
        let waker = shell.waker();
        let host = g.host().clone();
        let snap = Rc::new(Snap {
            g: g.clone(),
            model: RefCell::new(Model::new(loaded.layouts, gaps, loaded.active)),
            view: RefCell::new(None),
            waker,
            client: RefCell::new(None),
            control: Cell::new(false),
            saved,
        });
        let caps_handle = handle.clone();
        let after_host = host.clone();
        let told = {
            let snap = Rc::downgrade(&snap);
            Rc::new(move |act, at| {
                if let Some(snap) = snap.upgrade() {
                    snap.act(act, at);
                }
            })
        };
        let gone = {
            let snap = Rc::downgrade(&snap);
            Rc::new(move || {
                if let Some(snap) = snap.upgrade() {
                    snap.close_card();
                }
            })
        };
        *snap.view.borrow_mut() = Some(View::new(
            handle,
            Rc::new(move || -> Caps { caps_handle.caps() }),
            Rc::new(move |wait: u32, run: Box<dyn FnOnce()>| {
                let mut run = Some(run);
                let _ = after_host.after(wait, move |_| {
                    if let Some(run) = run.take() {
                        run();
                    }
                });
            }),
            told,
            gone,
        ));
        let cleared = Rc::clone(&snap);
        bingux_shell_host::on_shutdown(move || {
            if let Some(view) = cleared.view.borrow_mut().take() {
                view.clear();
            }
        });
        if let Err(error) = listen(&g, &snap, &key) {
            host.say(
                LogLevel::Warn,
                &format!("snap-zones: it could not listen to the compositor: {error}"),
            );
        }
    })
}

/// Hears the moves of windows, Control, and the key of the card.
fn listen(g: &Gnoblin, snap: &Rc<Snap>, key: &str) -> gnoblin::Result<()> {
    let state = WindowState::get(&g.objects()?.std()?)?;
    {
        let snap = Rc::clone(snap);
        state
            .on_move_started(move |_, client, x, y| snap.moving(&client, x, y))?
            .keep();
    }
    {
        let snap = Rc::clone(snap);
        state
            .on_move_updated(move |_, _, x, y| snap.moved_to(x, y))?
            .keep();
    }
    {
        let snap = Rc::clone(snap);
        state
            .on_move_ended(move |_, _, x, y, dropped| snap.ended(x, y, dropped))?
            .keep();
    }
    // Control is read from the keys the seat shows, which take nothing from anyone.
    g.host().seat()?.observe(OBSERVE_ID, "keys")?;
    let seat = g.input()?.primary()?;
    {
        let snap = Rc::clone(snap);
        let _ = g.host().on_signal_named("tree", "event", move |_, event| {
            let text = |at: usize| match event.value(at) {
                Some(PluginValue::Text(text)) => text.to_owned(),
                _ => String::new(),
            };
            if text(3) != "observed_key" || !text(7).starts_with("Control") {
                return;
            }
            let held = matches!(event.value(12), Some(PluginValue::Bool(true)));
            if snap.control.replace(held) != held {
                snap.moved_to_last();
            }
        })?;
    }
    {
        let snap = Rc::clone(snap);
        seat.bind_with(
            key,
            Some(move |_: &Gnoblin, _event| {
                snap.open_card()?;
                Ok(true)
            }),
            None,
        )?;
    }
    Ok(())
}

impl Snap {
    /// Control went down or up: the pointer has not moved, but what is under it has changed.
    fn moved_to_last(&self) {
        let last = self.model.borrow().drag().map(|drag| drag.pointer);
        if let Some((x, y)) = last {
            self.moved_to(x, y);
        }
    }
}

/// The entry point Gnoblin calls when it loads the plugin: a native plugin, a library in the compositor's process.
#[gnoblin::main]
fn entry(g: &Gnoblin) -> gnoblin::Result<()> {
    run(g)
}
