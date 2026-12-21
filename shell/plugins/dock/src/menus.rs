//! What the dock's menus hold and do (`DockAppMenu.qml`, `DockFolderMenu.qml`, `DockWindowMenu.qml`): the rows are read from the
//! model here, drawn by the plugin's popups on the desktop menu component, and each row's action is a method of [`Dock`].

use std::time::Instant;

use crate::dock::Dock;
use crate::effects::Effect;
use crate::matching::Card;
use crate::media::Player;
use crate::windows::{Act, WindowId};

/// The longest a menu row's text is (`menuLabel`).
const LABEL_LIMIT: usize = 256;

/// A row's text: the given one, else the fallback, cut to 256 characters (`menuLabel`).
pub fn menu_label(value: &str, fallback: &str) -> String {
    let text = if value.is_empty() { fallback } else { value };
    text.chars().take(LABEL_LIMIT).collect()
}

/// One window of the app menu's "Open windows" section.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowRow {
    pub id: WindowId,
    pub label: String,
    /// The window that is active, or the last that was while none is (`selectedWindow`).
    pub selected: bool,
}

/// What the app menu of a tile shows.
#[derive(Clone, Debug, PartialEq)]
pub struct AppMenu {
    pub group: String,
    /// The app's name: the heading of its desktop actions.
    pub name: String,
    pub icon: String,
    pub pinned: bool,
    /// "Pin to dock" is enabled: the app has a desktop entry or is pinned.
    pub can_pin: bool,
    /// "Launch new..." shows: the app has a desktop entry.
    pub has_entry: bool,
    /// The desktop actions, as (id, name), for an app that has a window.
    pub actions: Vec<(String, String)>,
    pub windows: Vec<WindowRow>,
    /// A launch waits: the "Loading..." row shows.
    pub loading: bool,
    /// How many notifications the app has: the menu is 320 wide, not 280.
    pub notifications: usize,
    /// The app's media players, each with a card over the rows.
    pub players: Vec<Player>,
    /// The app's newest notifications, each with a card over the rows.
    pub cards: Vec<Card>,
}

/// What the window-actions menu of a window holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowMenu {
    pub window: WindowId,
    pub minimised: bool,
}

impl Dock {
    /// What the app menu of the tile `id` shows (`DockAppMenu.qml:98-267`).
    pub fn app_menu(&self, id: &str) -> Option<AppMenu> {
        let group = self.group(id)?;
        let active = self.tracker.active_window(&group.windows);
        let none_active = self.tracker.active_toplevel().is_none();
        let last_active = self.tracker.last_active();
        let windows = group
            .windows
            .iter()
            .filter_map(|id| self.tracker.window(*id))
            .map(|window| WindowRow {
                id: window.id,
                label: menu_label(&window.title, &group.id),
                selected: active == Some(window.id)
                    || (none_active && last_active == Some(window.id)),
            })
            .collect();
        let actions = match &group.entry {
            Some(entry) if !group.windows.is_empty() => entry
                .actions
                .iter()
                .map(|action| {
                    (
                        action.id.clone(),
                        menu_label(&action.name, "Application action"),
                    )
                })
                .collect(),
            _ => Vec::new(),
        };
        Some(AppMenu {
            group: group.id.clone(),
            name: self.app_name(group),
            icon: self.icon_name(group),
            pinned: self.is_pinned(group),
            can_pin: group.entry.is_some() || self.is_pinned(group),
            has_entry: group.entry.is_some(),
            actions,
            windows,
            loading: self.launching(&group.id),
            notifications: self.notification_count(group),
            players: self.players_of(group),
            cards: self.notification_cards(group),
        })
    }

    /// The window-actions menu of a window.
    pub fn window_menu(&self, id: WindowId) -> Option<WindowMenu> {
        self.tracker.window(id).map(|window| WindowMenu {
            window: id,
            minimised: window.minimised,
        })
    }

    /// "Pin to dock" and "Unpin from dock".
    pub fn menu_pin(&mut self, group: &str, now: Instant) {
        let Some(pinned) = self.group(group).map(|group| self.is_pinned(group)) else {
            return;
        };
        self.set_pinned(group, !pinned, now);
    }

    /// A desktop action of an app: the launcher runs it.
    pub fn launch_action(&mut self, group: &str, action: &str) {
        let Some(entry) = self.group(group).and_then(|group| group.entry.clone()) else {
            return;
        };
        self.effects.push(Effect::LaunchAction {
            desktop_id: entry.id,
            action: action.to_owned(),
        });
    }

    /// A window row of the app menu was chosen: its window comes forward, restored if it was minimised.
    pub fn menu_activate(&mut self, window: WindowId) {
        let minimised = self
            .tracker
            .window(window)
            .is_some_and(|window| window.minimised);
        let mut acts = Vec::new();
        if minimised {
            acts.push(Act::Minimise(window, false));
        }
        acts.push(Act::Activate(window));
        self.act(acts);
    }

    /// The window row's "×".
    pub fn menu_close(&mut self, window: WindowId) {
        self.act(vec![Act::Close(window)]);
    }

    /// A row of the window-actions menu.
    pub fn window_act(&mut self, act: Act) {
        self.act(vec![act]);
    }
}
