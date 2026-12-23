//! The outputs as the compositor has them now, for the code that needs them and has no surface of its own on each: a plugin that
//! places a card on an output, or a tool that covers every output, asks here instead of keeping a surface on each output only to
//! be told about them.

use gnoblin::{Host, Result};

use crate::stage::{Nid, OutputInfo};

/// Reads the outputs from the compositor's tree.
///
/// # Errors
///
/// The compositor refused to list its outputs.
pub fn read(host: &Host) -> Result<Vec<OutputInfo>> {
    Ok(host
        .outputs()?
        .iter()
        .map(|screen| OutputInfo {
            id: Nid(screen.id().0),
            connector: screen.get_text("connector").unwrap_or_default(),
            x: screen.get_f64("x").unwrap_or(0.0),
            y: screen.get_f64("y").unwrap_or(0.0),
            width: screen.get_f64("width").unwrap_or(0.0),
            height: screen.get_f64("height").unwrap_or(0.0),
            scale: screen.get_f64("output_scale").unwrap_or(1.0),
            enabled: screen.get_bool("enabled").unwrap_or(true),
            primary: screen.get_bool("primary").unwrap_or(false),
        })
        .collect())
}

/// The outputs as the compositor has them now: none when it cannot say.
pub fn outputs(host: &Host) -> Vec<OutputInfo> {
    read(host).unwrap_or_default()
}
