//! The plugin events search sends and hears (`design/shell.md`, "Decisions"; `design/surfaces/search.md`).

/// The name of the panel in `bingux.panel.*` events.
pub const PANEL: &str = "search";

/// A control that owns no panel asks for one: panel, action (`toggle`, `open` or `close`), the control's rectangle (x, y, width,
/// height) in global logical pixels and the output's connector.
pub const REQUEST: &str = "bingux.panel.request";
/// A plugin's panel opened or closed; the argument is the panel's name. Every other plugin closes its popups when one opens.
pub const OPENED: &str = "bingux.panel.opened";
pub const CLOSED: &str = "bingux.panel.closed";

/// The bare Super tap of `search-keys`.
pub const TAP: &str = bingux_search_wire::TAP;

/// An application is being started from search: the dock shows a pill under its tile until it ends. Arguments: the desktop id
/// and the name; for the end, the id.
pub const DOCK_START: &str = "bingux.dock.launch-start";
pub const DOCK_END: &str = "bingux.dock.launch-end";
/// An application row's menu pins or unpins an application. Arguments: the desktop id and whether it is pinned.
pub const DOCK_PIN: &str = "bingux.dock.pin";
/// The dock was used: search closes (`applicationInteracted`).
pub const DOCK_INTERACTED: &str = "bingux.dock.interacted";
