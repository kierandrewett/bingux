//! The dock's preferences: what `bingux.toml` says under `[desktop]` (`BinguxPreferences.qml`, `Dock.qml:44-68, 728-749`), and
//! where the dock writes what it changes.

use std::collections::BTreeMap;

use bingux_config::schema::{Desktop, DockApps, DockFolder};

use crate::folders::{Folder, Layout};
use crate::layout::Alignment;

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

    /// The part of `bingux.toml` that saving `layout` changes: the folders when they differ, and the pins and order when the
    /// layout is saved in the preferences.
    pub fn patch(&self, layout: &Layout) -> serde_json::Value {
        let mut desktop = serde_json::Map::new();
        if layout.folders != self.layout.folders {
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
        desktop.insert(
            "dock_apps".to_owned(),
            serde_json::to_value(DockApps {
                pinned_apps: layout.pinned.clone(),
                order: layout.order.clone(),
            })
            .unwrap_or_default(),
        );
        serde_json::json!({ "desktop": desktop })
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
        let mut desktop = Desktop::default();
        desktop.dock_size = 40;
        desktop.dock_alignment = "right".into();
        desktop.dock_click = "focus".into();
        desktop.dock_middle_click = "close".into();
        desktop.dock_scroll = "none".into();
        desktop.dock_scroll_direction = "reverse".into();
        desktop.dock_apps = Some(DockApps {
            pinned_apps: vec!["a".into(), "b".into()],
            order: vec!["b".into(), "a".into()],
        });
        desktop.dock_folders = vec![DockFolder {
            id: "folder:1".into(),
            name: "Work".into(),
            color: "red".into(),
            apps: vec!["a".into(), "b".into()],
        }];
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
    fn a_patch_writes_the_layout_and_the_folders_only_when_they_changed() {
        let prefs = Prefs::default();
        let mut layout = Layout::default();
        layout.pinned = vec!["a".into()];
        let patch = prefs.patch(&layout);
        assert_eq!(patch["desktop"]["dock_apps"]["pinned_apps"][0], "a");
        assert!(patch["desktop"].get("dock_folders").is_none());
        layout.folders.push(Folder {
            id: "folder:1".into(),
            name: "F".into(),
            color: "blue".into(),
            apps: vec!["a".into(), "b".into()],
        });
        let patch = prefs.patch(&layout);
        assert_eq!(patch["desktop"]["dock_folders"][0]["id"], "folder:1");
    }
}
