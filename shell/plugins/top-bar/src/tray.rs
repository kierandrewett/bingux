//! The tray: StatusNotifierItems from `bingux-sni`, read and driven on a worker thread.
//!
//! The D-Bus calls block, so one worker owns the [`Tray`]. It reads the items at start and again whenever its watch fires (or
//! every 30 s, in case a signal was missed), and does what the plugin asks: a click, the wheel, a menu to read or an event of a
//! menu entry. What it finds goes back through a queue the plugin drains. When the session bus or the watcher cannot be had
//! the tray stays empty and the bar shows no tray.

use std::rc::Rc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};

use bingux_shell_host::LateWaker;

use crate::wire::{self, Outbox};
use std::time::{Duration, Instant};

use bingux_sni::{Bus, Item, Menu, MenuEvent, Orientation, Tray};

use crate::model::TrayItem;

/// How often the items are read when no signal said so.
const REFRESH: Duration = Duration::from_secs(30);
/// How long after a change the items are read again.
const SETTLE: Duration = Duration::from_secs(1);

/// What the plugin asks the worker.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    /// A left click: the item's primary action; the item places its own window near `x`, `y`.
    Activate {
        key: String,
        x: i32,
        y: i32,
    },
    /// A middle click.
    Secondary {
        key: String,
        x: i32,
        y: i32,
    },
    /// An item with no menu of its own asked for one (`ContextMenu`).
    ContextMenu {
        key: String,
        x: i32,
        y: i32,
    },
    Scroll {
        key: String,
        delta: i32,
    },
    /// Read the item's menu.
    Menu {
        key: String,
    },
    /// An entry of a menu was clicked, hovered, opened or closed.
    Event {
        key: String,
        id: i32,
        event: MenuEvent,
    },
    /// The entry is about to show its children.
    AboutToShow {
        key: String,
        id: i32,
    },
}

/// What the worker tells the plugin.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    Items(Vec<Item>),
    Menu {
        key: String,
        menu: Menu,
    },
    /// The menu could not be read.
    MenuFailed {
        key: String,
    },
}

/// The plugin's side.
pub struct Handle {
    commands: Sender<Command>,
    messages: Receiver<Message>,
}

impl Handle {
    pub fn send(&self, command: Command) {
        let _ = self.commands.send(command);
    }

    pub fn drain(&self) -> Vec<Message> {
        self.messages.try_iter().collect()
    }
}

/// Starts the worker on the session bus.
pub fn start(wake: &LateWaker) -> Handle {
    let (commands, command_queue) = mpsc::channel();
    let (sender, messages) = wire::channel(wake);
    let _ = std::thread::Builder::new()
        .name("top-bar-tray".to_owned())
        .spawn(move || {
            if let Ok(tray) = Bus::session().and_then(Tray::start) {
                work(&tray, &command_queue, &sender);
            }
        });
    Handle { commands, messages }
}

fn work(tray: &Tray, commands: &Receiver<Command>, sender: &Outbox<Message>) {
    let watch = tray.watch().ok();
    let mut items: Vec<Item> = Vec::new();
    let mut due = Instant::now();
    loop {
        let changed = watch.as_ref().is_some_and(|w| w.changed());
        if changed || Instant::now() >= due {
            // An item that has just registered may not answer yet, and the tray leaves out one that cannot be read: after a
            // change the items are read once more a moment later, instead of waiting for the next regular read.
            due = Instant::now() + if changed { SETTLE } else { REFRESH };
            let next = tray.items().unwrap_or_default();
            if next != items {
                items = next;
                if sender.send(Message::Items(items.clone())).is_err() {
                    return;
                }
            }
        }
        let command = match commands.recv_timeout(Duration::from_millis(200)) {
            Ok(command) => command,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => return,
        };
        let find = |key: &str| items.iter().find(|item| item.key == key);
        match command {
            Command::Activate { key, x, y } => {
                if let Some(item) = find(&key) {
                    let _ = tray.activate(item, x, y);
                }
            }
            Command::Secondary { key, x, y } => {
                if let Some(item) = find(&key) {
                    let _ = tray.secondary_activate(item, x, y);
                }
            }
            Command::ContextMenu { key, x, y } => {
                if let Some(item) = find(&key) {
                    let _ = tray.context_menu(item, x, y);
                }
            }
            Command::Scroll { key, delta } => {
                if let Some(item) = find(&key) {
                    let _ = tray.scroll(item, delta, Orientation::Vertical);
                }
            }
            Command::Menu { key } => {
                let message = match find(&key).map(|item| tray.menu(item)) {
                    Some(Ok(menu)) => Message::Menu { key, menu },
                    _ => Message::MenuFailed { key },
                };
                if sender.send(message).is_err() {
                    return;
                }
            }
            Command::Event { key, id, event } => {
                if let Some(item) = find(&key) {
                    let _ = tray.menu_event(item, id, event);
                }
            }
            Command::AboutToShow { key, id } => {
                if let Some(item) = find(&key) {
                    let _ = tray.about_to_show(item, id);
                }
            }
        }
    }
}

/// Whether `icon` may be looked up as a theme name (`isSafeIconSource`, without the `image://` provider the QML shell had).
pub fn is_safe_icon(icon: &str) -> bool {
    let mut chars = icon.chars();
    icon.len() <= 256
        && chars.next().is_some_and(|c| c.is_ascii_alphanumeric())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// Whether the item is Tailscale's, which draws a glyph of its own when it has no icon name (`isTailscaleItem`).
fn is_tailscale(item: &Item) -> bool {
    let title = item.title.to_lowercase();
    let tooltip = item.tooltip.title.to_lowercase();
    item.id.starts_with("systray_")
        && (title == "disconnected" || title.contains("tailscale") || tooltip.contains("tailscale"))
}

/// An item as the bar shows it.
pub fn bar_item(item: &Item) -> TrayItem {
    let (name, pixmaps) = item.current_icon();
    let pixmap = pixmaps
        .iter()
        .filter(|p| p.is_valid())
        .max_by_key(|p| p.width);
    let usable = is_safe_icon(name);
    let icon = if usable {
        name.to_owned()
    } else if pixmap.is_some() {
        String::new()
    } else {
        "application-x-executable".to_owned()
    };
    TrayItem {
        key: item.key.clone(),
        name: item.display_title().to_owned(),
        icon,
        pixmap: pixmap
            .filter(|_| !usable)
            .map(|p| (p.width, p.height, Rc::new(p.to_rgba()))),
        has_menu: item.menu.is_some(),
        only_menu: item.item_is_menu,
        // The QML's icon is empty, or an image the shell serves for pixmaps, when the item names no icon.
        fallback_glyph: is_tailscale(item) && name.is_empty(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str, title: &str, icon_name: &str) -> Item {
        Item {
            key: ":1.7/StatusNotifierItem".to_owned(),
            id: id.to_owned(),
            title: title.to_owned(),
            category: bingux_sni::Category::ApplicationStatus,
            status: bingux_sni::Status::Active,
            icon_name: icon_name.to_owned(),
            icon_theme_path: String::new(),
            icon_pixmaps: Vec::new(),
            overlay_icon_name: String::new(),
            overlay_icon_pixmaps: Vec::new(),
            attention_icon_name: String::new(),
            attention_icon_pixmaps: Vec::new(),
            tooltip: bingux_sni::Tooltip::default(),
            item_is_menu: false,
            menu: None,
        }
    }

    #[test]
    fn a_tailscale_item_without_an_icon_name_draws_the_built_in_glyph() {
        assert!(bar_item(&item("systray_4711", "Tailscale", "")).fallback_glyph);
        assert!(bar_item(&item("systray_4711", "Disconnected", "")).fallback_glyph);
        // Another application, an item whose id is not the library's, and one that names an icon draw their own.
        assert!(!bar_item(&item("systray_4711", "Mail", "")).fallback_glyph);
        assert!(!bar_item(&item("tailscale", "Tailscale", "")).fallback_glyph);
        assert!(!bar_item(&item("systray_4711", "Tailscale", "network-vpn")).fallback_glyph);
    }

    #[test]
    fn only_plain_theme_names_are_looked_up() {
        assert!(is_safe_icon("network-wired-symbolic"));
        assert!(is_safe_icon("org.example.App"));
        assert!(!is_safe_icon(""));
        assert!(!is_safe_icon("../etc/passwd"));
        assert!(!is_safe_icon("/usr/share/icons/x.png"));
        assert!(!is_safe_icon(&"a".repeat(300)));
    }
}
