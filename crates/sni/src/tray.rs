//! The tray: a host of StatusNotifierItems.

use std::sync::atomic::{AtomicU32, Ordering};

use bingux_system::{Bus, Result, SignalRule, Watch};

use crate::item::{self, Item, split_key};
use crate::menu::{self, Menu, MenuEvent};
use crate::{ITEM_INTERFACE, MENU_INTERFACE, WATCHER_NAME, WATCHER_PATH, watcher};

static HOSTS: AtomicU32 = AtomicU32::new(0);

/// A scroll direction.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Orientation {
    Vertical,
    Horizontal,
}

/// A StatusNotifierHost.
pub struct Tray {
    bus: Bus,
    /// The watcher, when this process serves it. Kept alive while this tray
    /// is.
    _watcher: Option<watcher::Watcher>,
}

impl Tray {
    /// Start a host on `bus` (the session bus). Serves the watcher when no
    /// other process does.
    pub fn start(bus: Bus) -> Result<Self> {
        let watcher = watcher::serve(&bus)?;
        let host = format!(
            "org.kde.StatusNotifierHost-{}-{}",
            std::process::id(),
            HOSTS.fetch_add(1, Ordering::Relaxed)
        );
        bus.own_name(&host)?;
        bus.call_unit(
            WATCHER_NAME,
            WATCHER_PATH,
            WATCHER_NAME,
            "RegisterStatusNotifierHost",
            &(host.as_str(),),
        )?;
        Ok(Self {
            bus,
            _watcher: watcher,
        })
    }

    /// The keys the watcher lists, in the order they registered.
    pub fn registered(&self) -> Result<Vec<String>> {
        self.bus.get_property(
            WATCHER_NAME,
            WATCHER_PATH,
            WATCHER_NAME,
            "RegisteredStatusNotifierItems",
        )
    }

    /// The item registered as `key`, read now. It fails when the item does not answer: it went away this moment, or it
    /// registered before it serves its properties.
    pub fn read(&self, key: &str) -> Result<Item> {
        item::read(&self.bus, key)
    }

    /// The registered items, read now. An item that cannot be read is left out.
    pub fn items(&self) -> Result<Vec<Item>> {
        Ok(self
            .registered()?
            .iter()
            .filter_map(|key| self.read(key).ok())
            .collect())
    }

    /// Fires when an item appears or goes, changes how it looks or what it
    /// says, or changes its menu.
    pub fn watch(&self) -> Result<Watch> {
        self.bus.watch(&Self::signals())
    }

    /// [`Tray::watch`], and `notify` is called on the watch's thread for each signal: a worker that waits for commands too is woken
    /// by it.
    pub fn watch_notify(&self, notify: impl Fn() + Send + 'static) -> Result<Watch> {
        self.bus.watch_notify(&Self::signals(), notify)
    }

    fn signals() -> Vec<SignalRule> {
        let from_watcher = SignalRule {
            sender: None,
            path: Some(WATCHER_PATH.into()),
            interface: Some(WATCHER_NAME.into()),
            ..SignalRule::default()
        };
        let items = SignalRule {
            interface: Some(ITEM_INTERFACE.into()),
            ..SignalRule::default()
        };
        let menus = SignalRule {
            interface: Some(MENU_INTERFACE.into()),
            ..SignalRule::default()
        };
        let properties = SignalRule {
            interface: Some("org.freedesktop.DBus.Properties".into()),
            member: Some("PropertiesChanged".into()),
            arg0: Some(ITEM_INTERFACE.into()),
            ..SignalRule::default()
        };
        vec![from_watcher, items, menus, properties]
    }

    fn call(&self, item: &Item, method: &str, args: &(i32, i32)) -> Result<()> {
        let (service, path) = split_key(&item.key);
        self.bus
            .call_unit(service, path, ITEM_INTERFACE, method, args)
    }

    /// The primary action (a left click). `x` and `y` are where, in screen
    /// coordinates, for the item to place a window.
    pub fn activate(&self, item: &Item, x: i32, y: i32) -> Result<()> {
        self.call(item, "Activate", &(x, y))
    }

    /// The secondary action (a middle click).
    pub fn secondary_activate(&self, item: &Item, x: i32, y: i32) -> Result<()> {
        self.call(item, "SecondaryActivate", &(x, y))
    }

    /// Ask the item to show its own context menu, for an item with no
    /// dbusmenu.
    pub fn context_menu(&self, item: &Item, x: i32, y: i32) -> Result<()> {
        self.call(item, "ContextMenu", &(x, y))
    }

    pub fn scroll(&self, item: &Item, delta: i32, orientation: Orientation) -> Result<()> {
        let (service, path) = split_key(&item.key);
        let orientation = match orientation {
            Orientation::Vertical => "vertical",
            Orientation::Horizontal => "horizontal",
        };
        self.bus.call_unit(
            service,
            path,
            ITEM_INTERFACE,
            "Scroll",
            &(delta, orientation),
        )
    }

    /// The item's menu, read whole.
    pub fn menu(&self, item: &Item) -> Result<Menu> {
        menu::layout(&self.bus, item)
    }

    /// Tell the item that entry `id` is about to be shown; `true` when the
    /// menu changed and should be read again.
    pub fn about_to_show(&self, item: &Item, id: i32) -> Result<bool> {
        menu::about_to_show(&self.bus, item, id)
    }

    /// Send an event for entry `id`. A click on an entry is
    /// [`MenuEvent::Clicked`].
    pub fn menu_event(&self, item: &Item, id: i32, event: MenuEvent) -> Result<()> {
        menu::event(&self.bus, item, id, event)
    }
}
