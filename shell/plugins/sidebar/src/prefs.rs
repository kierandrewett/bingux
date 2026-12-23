//! What the Bingux preferences say about the sidebar (`bingux.toml`, read through `bingux-config`).
//!
//! | Key                      | Effect                                                                                  |
//! | ------------------------ | --------------------------------------------------------------------------------------- |
//! | `desktop.sidebar`        | Off: the sidebar and its sensor never appear, and an open one hides.                     |
//! | `desktop.sidebar_edge`   | Forces the edge. Unset, `sidebar.ini` decides (default right).                           |
//! | `desktop.layout.sidebar` | Which panels the picker offers, and in which order. Empty: the picker is empty.          |
//! | `desktop.dock`           | The dock is on: the top-edge pill keeps clear of it.                                     |

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::geometry::Edge;
use crate::panel::Panel;

/// The preferences the sidebar reads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prefs {
    /// `desktop.sidebar` (`ShellPreferences.sidebarEnabled`).
    pub enabled: bool,
    /// `desktop.sidebar_edge`: set when the preferences choose the edge.
    pub edge: Option<Edge>,
    /// `desktop.dock` (`settings.dockEnabled`).
    pub dock: bool,
    /// `desktop.layout.sidebar`, in order, unknown names dropped (`contentTypes`).
    pub panels: Vec<Panel>,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            enabled: true,
            edge: None,
            dock: true,
            panels: Panel::ALL.to_vec(),
        }
    }
}

impl Prefs {
    /// The sidebar's preferences out of the desktop section.
    pub fn from_desktop(desktop: &bingux_config::schema::Desktop) -> Self {
        let panels = match desktop
            .layout
            .as_ref()
            .and_then(|layout| layout.get("sidebar"))
        {
            Some(names) => names.iter().filter_map(|name| Panel::named(name)).collect(),
            None => Panel::ALL.to_vec(),
        };
        Self {
            enabled: desktop.sidebar,
            edge: desktop.sidebar_edge.as_deref().and_then(Edge::named),
            dock: desktop.dock,
            panels,
        }
    }

    /// Reads `bingux.toml`. A file that does not read gives the defaults, as the QML's `data` has them until the helper replies.
    ///
    /// # Errors
    ///
    /// The file is not valid or holds a value the schema refuses.
    pub fn load() -> Result<Self, String> {
        bingux_config::load()
            .map(|loaded| Self::from_desktop(&loaded.config.desktop))
            .map_err(|error| error.to_string())
    }
}

/// The file the preferences are read from.
pub fn file() -> PathBuf {
    bingux_config::config_path()
}

/// A file's modification time and size: what tells that it changed.
pub fn stamp(path: &Path) -> Option<(SystemTime, u64)> {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use bingux_config::schema::Desktop;

    #[test]
    fn the_defaults_are_the_qml_s() {
        let prefs = Prefs::from_desktop(&Desktop::default());
        assert_eq!(prefs, Prefs::default());
        assert_eq!(prefs.panels.len(), 6);
        assert!(prefs.enabled && prefs.dock && prefs.edge.is_none());
    }

    #[test]
    fn a_layout_chooses_the_panels_and_their_order() {
        let desktop = Desktop {
            layout: Some(
                [(
                    "sidebar".to_owned(),
                    vec![
                        "tasks".to_owned(),
                        "bogus".to_owned(),
                        "terminal".to_owned(),
                    ],
                )]
                .into(),
            ),
            sidebar_edge: Some("top".to_owned()),
            sidebar: false,
            ..Desktop::default()
        };
        let prefs = Prefs::from_desktop(&desktop);
        assert_eq!(prefs.panels, [Panel::Tasks, Panel::Terminal]);
        assert_eq!(prefs.edge, Some(Edge::Top));
        assert!(!prefs.enabled);
    }

    #[test]
    fn an_edge_that_is_not_one_is_no_choice() {
        let mut desktop = Desktop {
            sidebar_edge: Some(String::new()),
            ..Desktop::default()
        };
        assert_eq!(Prefs::from_desktop(&desktop).edge, None);
        desktop.sidebar_edge = Some("bottom".to_owned());
        assert_eq!(Prefs::from_desktop(&desktop).edge, None);
    }
}
