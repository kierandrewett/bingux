//! `bingux-shell-host`: a Bingux shell surface on Gnoblin.
//!
//! Gnoblin draws no UI. A plugin draws into `buffer` nodes and the compositor shows them. This crate is everything a shell
//! plugin needs around the drawing, so that each surface (the top bar, the dock, a notification, the OSD) is a content and
//! a [`SurfaceSpec`], and nothing else:
//!
//! - [`Shell`]: one buffer node per surface per output, with hot-plug, scale changes and a debounce; room reserved with
//!   `desks.reserve`; popups as their own nodes over an outside-click catcher, with the keyboard taken and given back;
//!   input mapped from the compositor's events, with key repeat and the cursor shape; and a frame loop that paints only what
//!   asked for a frame and writes pixels only with damage.
//! - [`Look`]: corner radius, shadows, borders and backdrop blur as node effects, so the buffer stays tight to its card.
//! - [`Curve`] and [`Motion`]: compositor-side motion with Qt-compatible easing sampled for `set_timed`.
//! - [`Ready`](ready::Ready): what the session manager is told when it hosts the session, so it reveals the desktop only once
//!   every surface shows its first frame.
//! - [`Content`]: the seam to a renderer. The bingux-ui embed root implements it; [`Placeholder`] is a stand-in.
//! - [`follow`] (`embed`): the surfaces take the desktop's colour scheme and accent as they change, with no restart.
//! - [`Say`]: `log_at` for the plugin thread, a line that never waits for the log (the console log is a write to a pipe).
//! - [`start`]: the entry point of a native plugin, with [`on_shutdown`] and [`Worker`] for what must end with its generation; [`GnoblinStage`] is the [`Stage`] it runs on, and the tests run the same
//!   [`Shell`] on Gnoblin's test compositor.
//!
//! The crate names no Freya type and no Skia type: a renderer arrives as a [`Content`].

pub mod args;
pub mod chores;
pub mod content;
pub mod curve;
pub mod desktop;
pub mod dock_edge;
#[cfg(feature = "embed")]
pub mod embed;
#[cfg(feature = "embed")]
pub mod follow;
mod gnoblin_stage;
pub mod input;
pub mod inset;
pub mod install;
pub mod late_waker;
pub mod launch;
pub mod log;
mod look;
pub mod notifications;
pub mod outputs;
pub mod pace;
pub mod panels;
pub mod place;
pub mod placeholder;
pub mod probe;
pub mod ready;
mod run;
pub mod shell;
pub mod sound;
pub mod stage;
pub mod stall;
pub mod text_input;
pub mod timing;
pub mod worker;

pub use chores::Chores;
pub use content::{Attach, Button, Content, Cursor, Damage, Frame, Input, Modifiers, TouchPhase};
pub use curve::Curve;
/// How the blur behind a surface looks: Gnoblin's own blur settings (`gnoblin::blur`).
pub use gnoblin::blur::Settings as Blur;
pub use gnoblin_stage::GnoblinStage;
pub use inset::Insets;
pub use late_waker::LateWaker;
pub use log::Say;
pub use look::{Border, Caps, Look, Shadow};
pub use outputs::{OutputCache, on_change as on_outputs_change, outputs};
pub use place::{Align, Anchor, Edge, Margin, Rect, Side, Size};
pub use placeholder::{Block, Placeholder};
pub use run::{on_shutdown, start, timed_entry, watch};
pub use shell::{
    Band, Entrance, Factory, Handle, Hooks, Motion, MountId, MountSpec, Outputs, PopupId,
    PopupMotion, PopupSpec, Shell, SurfaceId, SurfaceSpec, Waker, WindowView, Zoom,
};
pub use stage::{Nid, OutputInfo, Rgba, Stage};
pub use worker::{Pending, SHUTDOWN_WAIT, Started, Stop, Woken, Worker};
