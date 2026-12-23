//! The Bingux login screen and lock screen of the session manager (bsm): a layer-shell client that draws the screen with
//! bingux-ui and talks to bsm over its control socket.
//!
//! bsm owns everything outside the greeter's own pixels: it keeps every desktop covered, runs the hand-overs, and authenticates
//! (PAM runs in `bsm-helper`, never here). The greeter draws what bsm reports and asks, and sends what the person chose.
//!
//! - [`model`]: what the greeter knows (accounts, selection, launch, conversation), with no I/O.
//! - [`machine`]: what each line from bsm and each act of the person does to the model, and what the program must then send
//!   and arm, with no I/O.
//! - [`link`]: the unix socket, on a thread of its own, reconnecting.
//! - [`progress`]: the startup stages in words.
//! - [`network`]: the corner's network mark, from `nmcli`.
//! - [`app`]: the program: the machine wired to the layer-shell client and the screen.

pub mod app;
pub mod link;
pub mod machine;
pub mod model;
pub mod network;
pub mod progress;
