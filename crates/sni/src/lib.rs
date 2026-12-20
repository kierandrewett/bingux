//! The system tray.
//!
//! [`Tray`] is a StatusNotifierHost: it serves the `org.kde.StatusNotifierWatcher`
//! name when nobody else does, registers itself as a host, and gives the
//! registered StatusNotifierItems as plain data ([`Item`]: id, title, icon
//! name or pixmaps, status, tooltip) and their `com.canonical.dbusmenu` menus
//! as a tree ([`Menu`]) with the actions to activate an item, scroll it and
//! send menu events. Nothing here draws; the shell turns the data into bar
//! buttons and a popup menu.
//!
//! The tray reads items fresh on every call ([`Tray::items`]); [`Tray::watch`]
//! says when to read again: an item appeared or went, changed an icon, title,
//! status or tooltip, or changed its menu.

mod item;
mod menu;
mod tray;
mod watcher;

pub use item::{Category, Item, Pixmap, Status, Tooltip};
pub use menu::{Menu, MenuEvent, MenuItem, Toggle};
pub use tray::{Orientation, Tray};

pub use bingux_system::{Bus, Error, ErrorKind, Result, Watch};

pub(crate) const WATCHER_NAME: &str = "org.kde.StatusNotifierWatcher";
pub(crate) const WATCHER_PATH: &str = "/StatusNotifierWatcher";
pub(crate) const ITEM_INTERFACE: &str = "org.kde.StatusNotifierItem";
pub(crate) const MENU_INTERFACE: &str = "com.canonical.dbusmenu";
