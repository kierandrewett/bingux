//! What the search plugin's two halves say to each other.
//!
//! The bare Super tap needs a hook in the compositor's input path (`input_filter`), which a program plugin cannot have, so
//! search is two Gnoblin plugins: a small native one (`shell/native/search-keys`) that reads the tap and lets every key through,
//! and the program plugin (`shell/plugins/search`) that draws the card. They talk with a plugin event.

/// Super was pressed and let go on its own: toggle the card.
pub const TAP: &str = "bingux.search.tap";
