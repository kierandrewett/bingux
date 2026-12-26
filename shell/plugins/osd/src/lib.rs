//! `osd`: the on-screen display: a card for volume, microphone and brightness feedback, on every output.
//!
//! ```kdl
//! osd {
//!     path "/path/to/libbingux_shell_osd.so"
//!     dock-clearance 104   // logical pixels from the bottom edge to the top of the dock, default 104
//! }
//! ```
//!
//! The card is 360 by 100 logical pixels with a level bar, 80 tall without one and 80 square for an action that is unavailable
//! (the surface takes the size of the card on show, and no more than the narrowest output leaves: `OsdCard.qml:66-67`), centred along the bottom of each output, `dock-clearance` plus 16 pixels up (the
//! QML put it 16 pixels over the dock: the dock's surface, its padding and the dock's own padding make 104 with the default
//! 72 pixel icons). It is a tight `overlay` buffer node that takes no input and never the keyboard, so a click goes through
//! it to the window below. Its look (corners of 24, the two 1 px outlines) is node effects; the picture is [`OsdCard`].
//!
//! Environment, read once as the QML shell reads it: `BINGUX_REDUCED_MOTION=1` plays every motion in no time. The
//! compositor's own reduced-motion setting and a renderer with no programs (the flat palette) do the same.
//!
//! # What shows a card
//!
//! - **Volume and microphone**: the default output and input of Gnoblin's audio service ([`service`], [`audio`]), by the
//!   rule `bingux-statusd` used: a level that moved by more than 0.004 or a mute that flipped on the same default device,
//!   gathered over 50 ms.
//! - **Brightness and other status cards**: the card supports them ([`bingux_ui::desktop::OsdReading::status`]), and
//!   [`Osd::show`] takes any record, but nothing in the shell produces one. Nor did the QML.
//! - **The compositor's own OSD requests** (`gnoblin.osd.requested`): Gnoblin has no equivalent event, so they are not shown.
//!
//! A record is on show for 1.5 s from the moment it is read; a newer one for the same monitor replaces it and restarts the
//! clock. A card that cannot be drawn yet (the host's font warm-up has not made the text engine, or the card's icon is not
//! rasterised) is not on show, so its record's time counts from the moment the card can be seen: a card asked for as the session
//! starts, on a busy machine with a cold disk, still appears and stays its 1.5 s.
//!
//! [`OsdCard`]: bingux_ui::desktop::OsdCard

pub mod audio;
pub mod service;
pub mod state;
pub mod surface;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Instant;

use bingux_shell_host::Say;
use bingux_shell_host::{Anchor, Attach, Band, Content, Margin, Shell, Size, SurfaceSpec};
use bingux_ui::desktop::OsdReading;
use bingux_ui::style::{Desk, Dim};
use gnoblin::{Gnoblin, LogLevel};

use crate::state::{Record, Targets};
use crate::surface::{Hub, OsdContent};

/// The gap between the card and what is under it, `Theme.gap * 2`.
const ABOVE_DOCK: u32 = 16;

/// The distance from the bottom edge to the top of the dock when the config says nothing: the dock's surface of 88 pixels,
/// plus its padding of 8 and the 8 pixels the QML adds (`dockTopFromBottom + dockPadding`).
pub const DOCK_CLEARANCE: u32 = 104;

/// What the config block says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Config {
    /// Logical pixels from the bottom edge to the top of the dock.
    pub dock_clearance: u32,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            dock_clearance: DOCK_CLEARANCE,
        }
    }
}

/// The OSD: the records on show, and the surface that draws them.
#[derive(Clone)]
pub struct Osd {
    hub: Rc<Hub>,
    config: Config,
    /// The surface and the way to change it: its size follows the card on show (`OsdCard.qml:66-67`).
    surface: Surface,
    /// The size the surface was last given.
    sized: Rc<Cell<(u32, u32)>>,
    /// The card last shown: what the surface is sized to again when an output's width changes.
    last: Rc<RefCell<Option<OsdReading>>>,
}

type Surface = Rc<RefCell<Option<(bingux_shell_host::Handle, bingux_shell_host::SurfaceId)>>>;

/// Gives the surface the size the card of `reading` has on the outputs `hub` knows, if that is not the size it has.
fn fit_to(hub: &Hub, surface: &Surface, sized: &Cell<(u32, u32)>, reading: &OsdReading) {
    let (width, height) = reading.card_size(hub.free_width());
    let size = (width.round() as u32, height.round() as u32);
    if sized.get() == size {
        return;
    }
    if let Some((handle, id)) = surface.borrow().as_ref() {
        sized.set(size);
        handle.set_surface(
            *id,
            Some(Size {
                width: size.0,
                height: size.1,
            }),
            None,
        );
    }
}

impl Osd {
    /// An OSD with nothing to show.
    pub fn new(config: Config) -> Self {
        Self {
            hub: Hub::new(),
            config,
            surface: Rc::new(RefCell::new(None)),
            sized: Rc::new(Cell::new(Self::full_size())),
            last: Rc::new(RefCell::new(None)),
        }
    }

    fn full_size() -> (u32, u32) {
        (
            Dim::DeskOsd.px().round() as u32,
            Desk::OSD_HEIGHT.round() as u32,
        )
    }

    /// Gives the surface the size the card of `reading` has: 100 px tall with a bar and 80 without, the icon alone 80 square,
    /// and no wider than the narrowest output leaves (`OsdCard.qml:66-67`). Every output's surface takes it.
    fn fit(&self, reading: &OsdReading) {
        *self.last.borrow_mut() = Some(reading.clone());
        fit_to(&self.hub, &self.surface, &self.sized, reading);
    }

    /// The surface's spec: bottom centre, tight to the card, above the dock, taking no input.
    pub fn spec(&self) -> SurfaceSpec {
        let mut spec = SurfaceSpec::new(
            "bingux-osd",
            Band::Overlay,
            Anchor::BOTTOM,
            Size {
                width: Self::full_size().0,
                height: Self::full_size().1,
            },
        );
        spec.margin = Margin {
            bottom: self.config.dock_clearance + ABOVE_DOCK,
            ..Margin::default()
        };
        spec.input = false;
        // Centred in the desktop area a sidebar leaves (`OsdSurface.qml:22-25`).
        spec.inset = true;
        spec
    }

    /// Puts the card on `shell`.
    pub fn install<S: bingux_shell_host::Stage>(&self, shell: &mut Shell<S>) {
        let hub = Rc::clone(&self.hub);
        let id = shell.add_surface(
            self.spec(),
            Box::new(move |attach: &Attach| -> Box<dyn Content> {
                Box::new(OsdContent::new(Rc::clone(&hub), attach))
            }),
        );
        *self.surface.borrow_mut() = Some((shell.handle(), id));
        // An output that goes or changes its mode moves the narrowest width: the surface follows without waiting for the next card.
        let (hub, surface, sized, last) = (
            Rc::downgrade(&self.hub),
            Rc::clone(&self.surface),
            Rc::clone(&self.sized),
            Rc::clone(&self.last),
        );
        self.hub.set_refit(Box::new(move || {
            if let (Some(hub), Some(reading)) = (hub.upgrade(), last.borrow().clone()) {
                fit_to(&hub, &surface, &sized, &reading);
            }
        }));
    }

    /// Shows `reading` on the outputs `targets` names, from `now`.
    pub fn show(&self, monitor: u32, targets: Targets, reading: OsdReading, now: Instant) {
        self.fit(&reading);
        self.hub.state.borrow_mut().show(
            Record {
                monitor,
                targets,
                reading,
            },
            now,
        );
        self.hub.wake();
    }
}

/// What `osd::show ICON LABEL [LEVEL [MAX]]` asks for: a card on every output. A status (no level) when `LEVEL` is left out.
///
/// The export is the way into the OSD for anything that is not the audio service: a `call` shortcut in `config.kdl`,
/// `gnoblinctl plugin call osd::show display-brightness-symbolic "" 0.72`, or the plugin that one day produces brightness.
fn export_show(g: &Gnoblin, osd: Osd) -> gnoblin::Result<()> {
    use gnoblin::Val;
    g.host().export("osd::show", move |args| {
        let text = |at: usize| match args.get(at) {
            Some(Val::Text(text)) => text.clone(),
            _ => String::new(),
        };
        let number = |at: usize, default: f64| match args.get(at) {
            Some(Val::Double(number)) => *number,
            Some(Val::Int(number)) => *number as f64,
            Some(Val::Uint(number)) => *number as f64,
            _ => default,
        };
        let (icon, label) = (text(0), text(1));
        if icon.is_empty() {
            return Ok(Val::Text("osd::show takes an icon name first".to_owned()));
        }
        let reading = if args.len() > 2 {
            OsdReading::new(icon, label, number(2, -1.0), number(3, 1.0))
        } else {
            OsdReading::status(icon, label)
        };
        osd.show(0, Targets::All, reading, Instant::now());
        Ok(Val::Text("shown".to_owned()))
    })?;
    Ok(())
}

/// A config setting that is a whole number.
fn whole(block: &gnoblin::config::Block, name: &str, default: u32) -> u32 {
    block
        .get(name)
        .ok()
        .flatten()
        .and_then(|node| node.int().ok())
        .and_then(|number| u32::try_from(number).ok())
        .unwrap_or(default)
}

/// The plugin: installs the card, follows the audio service and runs the shell until the compositor stops the plugin.
///
/// # Errors
///
/// A subscription to the compositor was refused.
pub fn run(g: &Gnoblin) -> gnoblin::Result<()> {
    let block = g.config()?;
    let config = Config {
        dock_clearance: whole(&block, "dock-clearance", DOCK_CLEARANCE),
    };
    let osd = Osd::new(config);
    let producer = osd.clone();
    let osd_for_export = osd.clone();
    let host = g.host().clone();
    let followed = g.clone();
    bingux_shell_host::start(g, move |shell| {
        osd.install(shell);
        if let Err(error) = bingux_shell_host::inset::follow(&followed, shell.handle(), |_, _| {}) {
            followed.host().say(
                LogLevel::Warn,
                &format!("osd: the sidebar's insets are not followed: {error}"),
            );
        }
    })?;
    let publish: service::Publish = Rc::new(move |reading| {
        producer.show(0, Targets::All, reading, Instant::now());
    });
    export_show(g, osd_for_export)?;
    match service::start(g, publish) {
        // The feed lives as long as the plugin: the listeners end with it.
        Ok(feed) => std::mem::forget(feed),
        Err(error) => host.say(
            LogLevel::Warn,
            &format!(
                "osd: the audio service is not available, so volume changes show no card: {error}"
            ),
        ),
    }
    Ok(())
}

/// The entry point Gnoblin calls when it loads the plugin: a native plugin, a library in the compositor's process.
#[gnoblin::main]
fn entry(g: &gnoblin::Gnoblin) -> gnoblin::Result<()> {
    run(g)
}
