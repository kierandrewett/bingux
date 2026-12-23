//! The dock's preferences: what `bingux.toml` says under `[desktop]` (`BinguxPreferences.qml`, `Dock.qml:44-68, 728-749`), and
//! where the dock writes what it changes.

use std::collections::BTreeMap;

use bingux_config::schema::{Desktop, DockApps, DockFolder};

use crate::folders::{Folder, Layout};
use crate::layout::Alignment;
use crate::state::DockState;

/// What a left click on a tile does (`desktop.dock_click`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Click {
    /// Minimise the app if it has the focus, else bring it back or open it.
    Toggle,
    /// Bring the app's window forward, or open it.
    Focus,
    /// Open a new window.
    Launch,
}

/// What a middle click does (`desktop.dock_middle_click`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Middle {
    Launch,
    Close,
    Nothing,
}

/// Which way the wheel over a tile goes through the app's windows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scroll {
    Cycle,
    Nothing,
}

/// How a tile shows an app: icon, text or both (`DesktopLayout.presentation`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Presentation {
    pub label: String,
    pub icon: String,
    pub show_icon: bool,
    pub show_text: bool,
}

/// The dock's preferences.
#[derive(Clone, Debug, PartialEq)]
pub struct Prefs {
    /// `desktop.dock`: whether the dock is there at all.
    pub enabled: bool,
    /// The icon size the dock stops at, 32 to 80.
    pub size: u32,
    pub alignment: Alignment,
    pub click: Click,
    pub middle: Middle,
    pub scroll: Scroll,
    /// `desktop.dock_scroll_direction = "reverse"`.
    pub reverse: bool,
    /// `desktop.dock_apps`: whether the layout is saved in the preferences, or still in the dock's own state file.
    pub saved: bool,
    pub layout: Layout,
    /// The state file's lists, kept to write what changed on top of them.
    pub state: DockState,
    display: BTreeMap<String, DisplayOptions>,
    container_display: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct DisplayOptions {
    display: Option<String>,
    label: Option<String>,
    icon: Option<String>,
}

impl Default for Prefs {
    fn default() -> Self {
        Self::from_desktop(&Desktop::default())
    }
}

impl Prefs {
    pub fn from_desktop(desktop: &Desktop) -> Self {
        let size = if desktop.dock_size > 0 {
            u32::try_from(desktop.dock_size).unwrap_or(56)
        } else {
            56
        };
        let layout = match &desktop.dock_apps {
            Some(apps) => Layout {
                pinned: apps.pinned_apps.clone(),
                order: apps.order.clone(),
                folders: folders_of(&desktop.dock_folders),
            },
            None => Layout {
                folders: folders_of(&desktop.dock_folders),
                ..Layout::default()
            },
        };
        Self {
            enabled: desktop.dock,
            size: size.clamp(1, 512),
            alignment: Alignment::parse(&desktop.dock_alignment),
            click: match desktop.dock_click.as_str() {
                "launch" => Click::Launch,
                "focus" => Click::Focus,
                _ => Click::Toggle,
            },
            middle: match desktop.dock_middle_click.as_str() {
                "close" => Middle::Close,
                "none" => Middle::Nothing,
                _ => Middle::Launch,
            },
            scroll: if desktop.dock_scroll == "none" {
                Scroll::Nothing
            } else {
                Scroll::Cycle
            },
            reverse: desktop.dock_scroll_direction == "reverse",
            saved: desktop.dock_apps.is_some(),
            layout,
            state: DockState::default(),
            display: desktop
                .widget_options
                .iter()
                .map(|(key, options)| {
                    (
                        key.clone(),
                        DisplayOptions {
                            display: options.display.clone(),
                            label: options.label.clone(),
                            icon: options.icon.clone(),
                        },
                    )
                })
                .collect(),
            container_display: desktop
                .containers
                .get("dock")
                .map(|container| container.display.clone())
                .unwrap_or_default(),
        }
    }

    /// How the tile of the application `identity` shows `label` and `icon` (`DesktopLayout.presentation` with the dock's native
    /// look: an icon and no text).
    pub fn presentation(&self, identity: &str, label: &str, icon: &str) -> Presentation {
        let options = self.display.get(&format!("app:{identity}"));
        let inherited = if self.container_display.is_empty() {
            "native"
        } else {
            self.container_display.as_str()
        };
        let mode = match options.and_then(|options| options.display.as_deref()) {
            None | Some("inherit" | "") => inherited,
            Some(mode) => mode,
        };
        let (show_icon, show_text) = match mode {
            "native" => (true, false),
            "text" => (false, true),
            "icons" => (true, false),
            _ => (true, true),
        };
        Presentation {
            label: options
                .and_then(|options| options.label.clone())
                .filter(|label| !label.is_empty())
                .unwrap_or_else(|| label.to_owned()),
            icon: options
                .and_then(|options| options.icon.clone())
                .filter(|icon| !icon.is_empty())
                .unwrap_or_else(|| icon.to_owned()),
            show_icon,
            show_text,
        }
    }

    /// The part of `bingux.toml` that saving `layout` changes, `before` being the layout the file has: the folders when they
    /// differ, and the pins and order when the layout is saved in the preferences. `None` when the file has nothing to change.
    pub fn patch(&self, before: &Layout, layout: &Layout) -> Option<serde_json::Value> {
        let mut desktop = serde_json::Map::new();
        if layout.folders != before.folders {
            desktop.insert(
                "dock_folders".to_owned(),
                serde_json::to_value(
                    layout
                        .folders
                        .iter()
                        .map(|folder| DockFolder {
                            id: folder.id.clone(),
                            name: folder.name.clone(),
                            color: folder.color.clone(),
                            apps: folder.apps.clone(),
                        })
                        .collect::<Vec<_>>(),
                )
                .unwrap_or_default(),
            );
        }
        if self.saved {
            desktop.insert(
                "dock_apps".to_owned(),
                serde_json::to_value(DockApps {
                    pinned_apps: layout.pinned.clone(),
                    order: layout.order.clone(),
                })
                .unwrap_or_default(),
            );
        }
        (!desktop.is_empty()).then(|| serde_json::json!({ "desktop": desktop }))
    }

    /// The state file after `layout` replaced `before`, when the layout is not saved in the preferences (`saveLayout`): the pins
    /// that were added and removed are noted on top of the file's own, and the order is replaced. `identity` maps a pin to the
    /// identity of its application.
    pub fn state_after(
        &self,
        before: &Layout,
        layout: &Layout,
        identity: &dyn Fn(&str) -> String,
    ) -> DockState {
        let added: Vec<&String> = layout
            .pinned
            .iter()
            .filter(|id| !before.pinned.contains(id))
            .collect();
        let removed: Vec<&String> = before
            .pinned
            .iter()
            .filter(|id| !layout.pinned.contains(id))
            .collect();
        let touched = |value: &String| {
            let value = identity(value);
            added.iter().any(|id| **id == value) || removed.iter().any(|id| **id == value)
        };
        let mut state = self.state.clone();
        state.pinned.retain(|value| !touched(value));
        state.pinned.extend(added.iter().map(|id| (*id).clone()));
        state.unpinned.retain(|value| !touched(value));
        state
            .unpinned
            .extend(removed.iter().map(|id| (*id).clone()));
        state.order = layout.order.clone();
        state
    }

    /// The state file as the dock last read or wrote it, and the layout it makes while the preferences do not save one
    /// (`pinnedApps`, `appOrder`): the pins of the file less the ones it removed, each as an application's identity.
    pub fn with_state(mut self, state: DockState, identity: &dyn Fn(&str) -> String) -> Self {
        self.state = state;
        self.resolve(identity);
        self
    }

    /// Makes the layout of the state file again, for the identities `identity` now gives.
    pub fn resolve(&mut self, identity: &dyn Fn(&str) -> String) {
        if self.saved {
            return;
        }
        let removed: Vec<String> = self.state.unpinned.iter().map(|id| identity(id)).collect();
        let mut pinned: Vec<String> = Vec::new();
        for id in &self.state.pinned {
            let id = identity(id);
            if !id.is_empty() && !removed.contains(&id) && !pinned.contains(&id) {
                pinned.push(id);
            }
        }
        self.layout.pinned = pinned;
        self.layout.order = self.state.order.clone();
    }
}

fn folders_of(saved: &[DockFolder]) -> Vec<Folder> {
    saved
        .iter()
        .map(|folder| Folder {
            id: folder.id.clone(),
            name: folder.name.clone(),
            color: folder.color.clone(),
            apps: folder.apps.clone(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_defaults_are_the_documented_ones() {
        let prefs = Prefs::default();
        assert!(prefs.enabled);
        assert_eq!(prefs.size, 56);
        assert_eq!(prefs.alignment, Alignment::Centre);
        assert_eq!(prefs.click, Click::Toggle);
        assert_eq!(prefs.middle, Middle::Launch);
        assert_eq!(prefs.scroll, Scroll::Cycle);
        assert!(!prefs.reverse);
        assert!(!prefs.saved);
        assert_eq!(prefs.layout, Layout::default());
    }

    #[test]
    fn the_saved_layout_and_the_choices_are_read() {
        let desktop = Desktop {
            dock_size: 40,
            dock_alignment: "right".into(),
            dock_click: "focus".into(),
            dock_middle_click: "close".into(),
            dock_scroll: "none".into(),
            dock_scroll_direction: "reverse".into(),
            dock_apps: Some(DockApps {
                pinned_apps: vec!["a".into(), "b".into()],
                order: vec!["b".into(), "a".into()],
            }),
            dock_folders: vec![DockFolder {
                id: "folder:1".into(),
                name: "Work".into(),
                color: "red".into(),
                apps: vec!["a".into(), "b".into()],
            }],
            ..Desktop::default()
        };
        let prefs = Prefs::from_desktop(&desktop);
        assert_eq!(prefs.size, 40);
        assert_eq!(prefs.alignment, Alignment::Right);
        assert_eq!(prefs.click, Click::Focus);
        assert_eq!(prefs.middle, Middle::Close);
        assert_eq!(prefs.scroll, Scroll::Nothing);
        assert!(prefs.reverse && prefs.saved);
        assert_eq!(prefs.layout.pinned, ["a", "b"]);
        assert_eq!(prefs.layout.folders[0].name, "Work");
    }

    #[test]
    fn a_tile_shows_an_icon_and_no_text_unless_the_options_say_otherwise() {
        let mut desktop = Desktop::default();
        desktop.widget_options.insert(
            "app:a".into(),
            bingux_config::schema::WidgetOptions {
                display: Some("both".into()),
                label: Some("Mine".into()),
                icon: None,
                width: None,
            },
        );
        let prefs = Prefs::from_desktop(&desktop);
        let plain = prefs.presentation("b", "B", "b-icon");
        assert_eq!((plain.show_icon, plain.show_text), (true, false));
        assert_eq!(plain.label, "B");
        let both = prefs.presentation("a", "A", "a-icon");
        assert_eq!((both.show_icon, both.show_text), (true, true));
        assert_eq!(
            (both.label.as_str(), both.icon.as_str()),
            ("Mine", "a-icon")
        );
    }

    #[test]
    fn a_saved_layout_patches_the_pins_and_the_folders_only_when_they_changed() {
        let prefs = Prefs {
            saved: true,
            ..Prefs::default()
        };
        let before = Layout::default();
        let mut layout = Layout {
            pinned: vec!["a".into()],
            ..Layout::default()
        };
        let patch = prefs.patch(&before, &layout).expect("a patch");
        assert_eq!(patch["desktop"]["dock_apps"]["pinned_apps"][0], "a");
        assert!(patch["desktop"].get("dock_folders").is_none());
        layout.folders.push(Folder {
            id: "folder:1".into(),
            name: "F".into(),
            color: "blue".into(),
            apps: vec!["a".into(), "b".into()],
        });
        let patch = prefs.patch(&before, &layout).expect("a patch");
        assert_eq!(patch["desktop"]["dock_folders"][0]["id"], "folder:1");
    }

    #[test]
    fn without_a_saved_layout_the_pins_go_to_the_state_file_and_only_the_folders_to_the_preferences()
     {
        let prefs = Prefs::default();
        assert!(!prefs.saved);
        let before = Layout::default();
        let layout = Layout {
            pinned: vec!["a".into()],
            order: vec!["a".into()],
            ..Layout::default()
        };
        assert!(prefs.patch(&before, &layout).is_none());
        let state = prefs.state_after(&before, &layout, &|id| id.to_owned());
        assert_eq!(
            (state.pinned.as_slice(), state.order.as_slice()),
            (&["a".to_owned()][..], &["a".to_owned()][..])
        );
        assert!(state.unpinned.is_empty());
        // Unpinning it notes the removal, and drops the addition.
        let mut after = prefs.clone();
        after.state = state;
        after.layout = layout.clone();
        let state = after.state_after(&layout, &before, &|id| id.to_owned());
        assert!(state.pinned.is_empty());
        assert_eq!(state.unpinned, ["a"]);
        // And the layout it makes reads the removal back.
        let read = Prefs::default().with_state(state, &|id| id.to_owned());
        assert!(read.layout.pinned.is_empty());
    }

    #[test]
    fn the_state_file_makes_the_layout_while_the_preferences_hold_none() {
        let state = DockState {
            pinned: vec!["a.desktop".into(), "b".into(), "b".into(), "c".into()],
            unpinned: vec!["c".into()],
            order: vec!["b".into(), "a".into()],
            observed: Vec::new(),
        };
        let prefs =
            Prefs::default().with_state(state, &|id| id.trim_end_matches(".desktop").to_owned());
        assert_eq!(prefs.layout.pinned, ["a", "b"]);
        assert_eq!(prefs.layout.order, ["b", "a"]);
    }
}
