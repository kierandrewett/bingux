//! The tray: StatusNotifierItems from `bingux-sni`, read and driven on a worker thread.
//!
//! The D-Bus calls block, so one worker owns the [`Tray`]. It reads the items at start and again whenever its watch fires (or
//! every 30 s, in case a signal was missed), and does what the plugin asks: a click, the wheel, a menu to read or an event of a
//! menu entry. What it finds goes back through a queue the plugin drains. When the session bus or the watcher cannot be had
//! the tray stays empty and the bar shows no tray, and the plugin's log says why; so it does for an item that is listed and cannot
//! be read.

use std::rc::Rc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};

use bingux_shell_host::LateWaker;

use bingux_shell_panes::wire::{self, Outbox};
use std::time::{Duration, Instant};

use bingux_sni::{Bus, Item, Menu, MenuEvent, Orientation, Tray};

use crate::model::TrayItem;

/// How often the items are read when no signal said so.
const REFRESH: Duration = Duration::from_secs(30);

/// How long a menu read ahead of a click stays good: a click after that reads the menu again.
const WARM_FOR: Duration = Duration::from_secs(3);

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
    /// Read the item's menu ahead of a click, while the pointer rests on its icon.
    Prefetch {
        key: String,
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
    /// The watch heard a signal of the tray: read the items. The watch's thread sends it, so the worker sleeps on its one queue
    /// until something comes, instead of looking at the watch every 200 ms.
    Changed,
    /// The plugin's side is gone: the worker ends. The worker holds senders of its own (the watch wakes it through one), so the queue
    /// never reports that the plugin's was dropped.
    Stop,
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
    /// What went wrong with the tray, for the plugin's log: it could not start, or an item that is listed could not be read.
    Trouble(String),
}

/// The plugin's side.
pub struct Handle {
    commands: Sender<Command>,
    messages: Receiver<Message>,
}

impl Drop for Handle {
    fn drop(&mut self) {
        let _ = self.commands.send(Command::Stop);
    }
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
    let wakes = commands.clone();
    let _ = std::thread::Builder::new()
        .name("top-bar-tray".to_owned())
        .spawn(move || match Bus::session().and_then(Tray::start) {
            Ok(tray) => work(&tray, &command_queue, &wakes, &sender),
            Err(error) => {
                let _ = sender.send(Message::Trouble(format!(
                    "the tray could not start: {error}"
                )));
            }
        });
    Handle { commands, messages }
}

/// What a read of the tray found.
struct Read {
    items: Vec<Item>,
    /// The items that are listed and did not answer, each with why.
    unread: Vec<(String, String)>,
}

/// The registered items as they read now, and what could not be read. An item that does not answer keeps what was last read of
/// it, so a read that fails for a moment does not take an icon out of the bar; one that has never answered is not shown until a
/// later read finds it ready, as Quickshell's host does not show an item before its properties came (`StatusNotifierHost::items`).
/// `None` when the watcher could not be asked: what is shown stays.
fn read_items(tray: &Tray, known: &[Item]) -> Option<Read> {
    let keys = tray.registered().ok()?;
    let mut unread = Vec::new();
    let items = keys
        .iter()
        .filter_map(|key| match tray.read(key) {
            Ok(item) => Some(item),
            Err(error) => {
                unread.push((key.clone(), error.to_string()));
                known.iter().find(|item| item.key == *key).cloned()
            }
        })
        .collect();
    Some(Read { items, unread })
}

fn work(
    tray: &Tray,
    commands: &Receiver<Command>,
    wakes: &Sender<Command>,
    sender: &Outbox<Message>,
) {
    let wakes = wakes.clone();
    let watch = tray.watch_notify(move || {
        let _ = wakes.send(Command::Changed);
    });
    if let Err(error) = &watch {
        let text = format!("the tray cannot hear changes, so it reads every 30 s: {error}");
        if sender.send(Message::Trouble(text)).is_err() {
            return;
        }
    }
    // Held for as long as the worker runs: dropping the watch ends its thread.
    let _watch = watch.ok();
    let mut items: Vec<Item> = Vec::new();
    // The items that are listed and could not be read, so a log line says it once, not at every read.
    let mut reported: Vec<String> = Vec::new();
    let mut due = Instant::now();
    // The menu of the item the pointer last rested on, read ahead of a click: the item's key, the menu and when it was read.
    let mut warm: Option<(String, Menu, Instant)> = None;
    let mut changed = false;
    loop {
        if changed || Instant::now() >= due {
            changed = false;
            due = Instant::now() + REFRESH;
            if let Some(Read {
                items: next,
                unread,
            }) = read_items(tray, &items)
            {
                for (key, error) in &unread {
                    if !reported.contains(key) {
                        let text = format!("the tray item {key} could not be read: {error}");
                        if sender.send(Message::Trouble(text)).is_err() {
                            return;
                        }
                    }
                }
                reported = unread.into_iter().map(|(key, _)| key).collect();
                if next != items {
                    items = next;
                    if sender.send(Message::Items(items.clone())).is_err() {
                        return;
                    }
                }
            }
        }
        // Asleep until a command or the watch's signal comes, or until the items are due to be read though no signal said so.
        let command = match commands.recv_timeout(due.saturating_duration_since(Instant::now())) {
            Ok(command) => command,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => return,
        };
        let find = |key: &str| items.iter().find(|item| item.key == key);
        match command {
            Command::Changed => changed = true,
            Command::Stop => return,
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
            Command::Prefetch { key } => {
                let fresh = warm
                    .as_ref()
                    .is_some_and(|(held, _, at)| *held == key && at.elapsed() <= WARM_FOR);
                if !fresh {
                    warm = find(&key)
                        .and_then(|item| tray.menu(item).ok())
                        .map(|menu| (key, menu, Instant::now()));
                }
            }
            Command::Menu { key } => {
                // The menu read while the pointer rested on the icon is the one a click right after it opens.
                let ready = match warm.take() {
                    Some((held, menu, at)) if held == key && at.elapsed() <= WARM_FOR => Some(menu),
                    _ => find(&key).and_then(|item| tray.menu(item).ok()),
                };
                let message = match ready {
                    Some(menu) => Message::Menu { key, menu },
                    None => Message::MenuFailed { key },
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
    use bingux_system::testing::{Fake, PrivateBus};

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

    const ITEM: &str = "/StatusNotifierItem";
    const ITEM_INTERFACE: &str = "org.kde.StatusNotifierItem";

    /// The tray worker on a private bus, and what it tells the plugin.
    struct Worker {
        commands: Option<mpsc::Sender<Command>>,
        messages: Receiver<Message>,
        thread: Option<std::thread::JoinHandle<()>>,
        shown: Vec<Item>,
        troubles: Vec<String>,
    }

    impl Worker {
        fn start(private: &PrivateBus) -> Self {
            let bus = private.bus();
            let (commands, command_queue) = mpsc::channel();
            let (outbox, messages) = wire::channel::<Message>(&LateWaker::new());
            let wakes = commands.clone();
            let thread = std::thread::spawn(move || {
                let tray = Tray::start(bus).expect("the tray starts");
                work(&tray, &command_queue, &wakes, &outbox);
            });
            Self {
                commands: Some(commands),
                messages,
                thread: Some(thread),
                shown: Vec::new(),
                troubles: Vec::new(),
            }
        }

        /// What the plugin shows once `wanted` holds of it, or `None` when it does not within `wait`.
        fn shown_when(
            &mut self,
            wait: Duration,
            wanted: impl Fn(&[Item]) -> bool,
        ) -> Option<Vec<Item>> {
            let end = Instant::now() + wait;
            loop {
                if wanted(&self.shown) {
                    return Some(self.shown.clone());
                }
                let left = end.checked_duration_since(Instant::now())?;
                match self.messages.recv_timeout(left) {
                    Ok(Message::Items(items)) => self.shown = items,
                    Ok(Message::Trouble(text)) => self.troubles.push(text),
                    _ => {}
                }
            }
        }
    }

    impl Drop for Worker {
        fn drop(&mut self) {
            if let Some(commands) = self.commands.take() {
                let _ = commands.send(Command::Stop);
            }
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
        }
    }

    /// An application that owns `name` on the bus. It serves the item's properties only when asked to.
    fn application(private: &PrivateBus, name: &str) -> (Bus, Fake) {
        let bus = private.bus();
        let fake = Fake::start(&bus, Some(name));
        (bus, fake)
    }

    fn serve(fake: &Fake, title: &str) {
        for (property, value) in [
            ("Id", "fake"),
            ("Title", title),
            ("IconName", "network-wired"),
        ] {
            fake.set(ITEM, ITEM_INTERFACE, property, value.to_owned());
        }
    }

    fn register(bus: &Bus, name: &str) {
        let watcher = "org.kde.StatusNotifierWatcher";
        bingux_system::testing::eventually("the watcher", || bus.name_has_owner(watcher));
        bus.call_unit(
            watcher,
            "/StatusNotifierWatcher",
            watcher,
            "RegisterStatusNotifierItem",
            &(name,),
        )
        .expect("the item registers");
    }

    fn titles(items: &[Item]) -> Vec<&str> {
        items.iter().map(|item| item.title.as_str()).collect()
    }

    #[test]
    fn an_item_that_registers_before_it_answers_is_shown_when_it_signals() {
        let private = PrivateBus::start();
        let mut worker = Worker::start(&private);
        let (bus, fake) = application(&private, "org.example.Early");
        register(&bus, "org.example.Early");
        // It does not answer yet: it is not shown, and the tray does not give up on it.
        assert!(
            worker
                .shown_when(Duration::from_millis(800), |items| !items.is_empty())
                .is_none(),
            "an item that cannot be read is not shown"
        );
        // The log hears of it once, not at every read.
        assert_eq!(worker.troubles.len(), 1, "{:?}", worker.troubles);
        assert!(worker.troubles[0].contains("org.example.Early"));
        serve(&fake, "Early");
        fake.emit(ITEM, ITEM_INTERFACE, "NewIcon", &());
        let shown = worker
            .shown_when(Duration::from_secs(5), |items| items.len() == 1)
            .expect("the item once it signals");
        assert_eq!(titles(&shown), ["Early"]);
    }

    #[test]
    fn a_read_that_fails_does_not_take_a_shown_item_out_of_the_bar() {
        let private = PrivateBus::start();
        let mut worker = Worker::start(&private);
        let (first_bus, first) = application(&private, "org.example.First");
        serve(&first, "First");
        register(&first_bus, "org.example.First");
        worker
            .shown_when(Duration::from_secs(5), |items| items.len() == 1)
            .expect("the first item");
        // The first item stops answering for a moment; a second one registers, which makes the tray read every item again.
        first.remove(ITEM);
        let (second_bus, second) = application(&private, "org.example.Second");
        serve(&second, "Second");
        register(&second_bus, "org.example.Second");
        let shown = worker
            .shown_when(Duration::from_secs(5), |items| items.len() == 2)
            .expect("both items");
        assert_eq!(titles(&shown), ["First", "Second"]);
    }
}
