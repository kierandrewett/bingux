//! `osd`: the on-screen display: a card for volume, microphone and brightness feedback, on every output.
//!
//! ```kdl
//! osd {
//!     path "/path/to/libbingux_shell_osd.so"
//! }
//! ```
//!
//! The block takes no other key. The card is 360 by 100 logical pixels with a level bar, 80 tall without one and 80 square for an
//! action that is unavailable (the surface takes the size of the card on show, and no more than the narrowest output leaves:
//! `OsdCard.qml:66-67`), centred along the bottom of each output, 16 pixels over the dock: it keeps the room the dock's top edge
//! leaves under it plus the dock's padding of 8, which the dock publishes (`bingux_shell_host::dock_edge`) and the card follows as
//! the dock's icons grow and shrink, so 120 pixels up with the default dock, and as the QML did (`dockTopFromBottom +
//! dockPadding`) while no dock reports. It is a tight `overlay` buffer node that takes no input and never the keyboard, so a click goes through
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
use bingux_shell_host::dock_edge::{self, Edge};
use bingux_shell_host::{
    Anchor, Attach, Band, Content, Handle, Margin, Shell, Size, SurfaceId, SurfaceSpec,
};
use bingux_ui::desktop::OsdReading;
use bingux_ui::style::{Desk, Dim};
use gnoblin::{Gnoblin, LogLevel};

use crate::state::{Record, Targets};
use crate::surface::{Hub, OsdContent};

/// The gap between the card and what is under it, `Theme.gap * 2`.
const ABOVE_DOCK: f64 = 16.0;

/// Where the card stands over the dock: the room the dock's edge leaves under it, and the surface once it is on a shell.
struct Placement {
    /// What the dock's edge says (`bingux_shell_host::dock_edge`), as a card keeps clear of it.
    inset: Cell<f64>,
    surface: RefCell<Option<(Handle, SurfaceId)>>,
}

impl Placement {
    /// The card's bottom margin: the dock's room and the gap over it.
    fn margin(&self) -> Margin {
        Margin {
            bottom: (self.inset.get() + ABOVE_DOCK).round().max(0.0) as u32,
            ..Margin::default()
        }
    }
}

/// The OSD: the records on show, and the surface that draws them.
#[derive(Clone)]
pub struct Osd {
    hub: Rc<Hub>,
    placement: Rc<Placement>,
    /// The size the surface was last given.
    sized: Rc<Cell<(u32, u32)>>,
    /// The card last shown: what the surface is sized to again when an output's width changes.
    last: Rc<RefCell<Option<OsdReading>>>,
}

/// Gives the surface the size the card of `reading` has on the outputs `hub` knows, if that is not the size it has.
fn fit_to(
    hub: &Hub,
    surface: &RefCell<Option<(Handle, SurfaceId)>>,
    sized: &Cell<(u32, u32)>,
    reading: &OsdReading,
) {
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

impl Default for Osd {
    fn default() -> Self {
        Self::new()
    }
}

impl Osd {
    /// An OSD with nothing to show, over a dock that has not reported ([`Edge::absent`]).
    pub fn new() -> Self {
        Self {
            hub: Hub::new(),
            placement: Rc::new(Placement {
                inset: Cell::new(Edge::absent().card_inset()),
                surface: RefCell::new(None),
            }),
            sized: Rc::new(Cell::new(Self::full_size())),
            last: Rc::new(RefCell::new(None)),
        }
    }

    /// The card stands over the dock's edge `edge` says (`dockSafeInset: dock.dockTopFromBottom + Theme.dockPadding`): it moves
    /// with the dock's icons and goes to where the QML put it for a dock that is gone.
    pub fn follow_dock(&self, edge: &Edge) {
        let inset = edge.card_inset();
        if self.placement.inset.replace(inset) == inset {
            return;
        }
        if let Some((handle, surface)) = self.placement.surface.borrow().as_ref() {
            handle.set_surface(*surface, None, Some(self.placement.margin()));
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
        fit_to(&self.hub, &self.placement.surface, &self.sized, reading);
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
        spec.margin = self.placement.margin();
        spec.input = false;
        // Centred in the desktop area a sidebar leaves (`OsdSurface.qml:22-25`).
        spec.inset = true;
        spec
    }

    /// Puts the card on `shell`.
    pub fn install<S: bingux_shell_host::Stage>(&self, shell: &mut Shell<S>) {
        let hub = Rc::clone(&self.hub);
        let surface = shell.add_surface(
            self.spec(),
            Box::new(move |attach: &Attach| -> Box<dyn Content> {
                Box::new(OsdContent::new(Rc::clone(&hub), attach))
            }),
        );
        *self.placement.surface.borrow_mut() = Some((shell.handle(), surface));
        // An output that goes or changes its mode moves the narrowest width: the surface follows without waiting for the next card.
        let (hub, placement, sized, last) = (
            Rc::downgrade(&self.hub),
            Rc::clone(&self.placement),
            Rc::clone(&self.sized),
            Rc::clone(&self.last),
        );
        self.hub.set_refit(Box::new(move || {
            if let (Some(hub), Some(reading)) = (hub.upgrade(), last.borrow().clone()) {
                fit_to(&hub, &placement.surface, &sized, &reading);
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

/// The plugin: installs the card, follows the audio service and the dock's edge, and runs the shell until the compositor stops
/// the plugin.
///
/// # Errors
///
/// A subscription to the compositor was refused.
pub fn run(g: &Gnoblin) -> gnoblin::Result<()> {
    let osd = Osd::new();
    let producer = osd.clone();
    let osd_for_export = osd.clone();
    let placed = osd.clone();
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
    dock_edge::follow(&host, "osd", move |edge| placed.follow_dock(&edge));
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
