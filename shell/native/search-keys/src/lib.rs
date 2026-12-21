//! `search-keys`: the bare Super tap that opens search, as a native Gnoblin plugin.
//!
//! A tap of Super is Super pressed and let go on its own. Reading it needs a hook in the compositor's input path
//! (`input_filter`), which a program plugin cannot have, so search is two plugins (`design/shell.md`, "Decisions"): this one
//! reads the keys, passes every one of them on (Super still reaches the client, and Super with another key is that key's chord as
//! before) and sends the program plugin ([`bingux_search_wire::TAP`]) a plugin event for each tap. It draws nothing and decides
//! nothing about the card.
//!
//! ```kdl
//! search-keys {
//!     path "/path/to/libbingux_search_keys.so"
//! }
//! ```
//!
//! Gnoblin's bundled overview opens on the same tap; turn it off (`overview false`) in a session that runs search.

mod tap;

use std::cell::RefCell;
use std::sync::Arc;

use gnoblin::hooks::{InputKind, Verdict};
use gnoblin::{Gnoblin, LogLevel};

thread_local! {
    /// The plugin's root, for what the input filter posts to the plugin thread: the filter runs on the compositor's thread,
    /// which cannot hold it.
    static ROOT: RefCell<Option<Gnoblin>> = const { RefCell::new(None) };
}

#[gnoblin::main]
fn main(g: &Gnoblin) -> gnoblin::Result<()> {
    let host = g.host();
    let tap = Arc::new(tap::Tap::default());
    let poster = host.poster();
    ROOT.with(|root| *root.borrow_mut() = Some(g.clone()));
    host.input_filter(0, move |event, _| {
        if matches!(
            event.kind,
            InputKind::Key
                | InputKind::PointerButton
                | InputKind::PointerAxis
                | InputKind::PointerScroll
        ) && tap.tapped(event)
        {
            // Dropped unrun when the plugin goes, which ends the tap with it.
            let _ = poster.post(move |_| {
                ROOT.with(|root| {
                    if let Some(g) = root.borrow().as_ref()
                        && let Err(error) = g.emit_event(bingux_search_wire::TAP, &[])
                    {
                        g.host().log_at(
                            LogLevel::Warn,
                            &format!("search-keys: the tap was not sent: {error}"),
                        );
                    }
                });
            });
        }
        // Every key goes on: Super still reaches the client.
        Verdict::Pass
    })?;
    g.log("search-keys: a tap of Super opens search");
    Ok(())
}
