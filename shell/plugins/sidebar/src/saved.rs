//! What the sidebar remembers (`sidebar.ini`, `TerminalSidebar.qml:415-424`).
//!
//! | Key              | Default    |
//! | ---------------- | ---------- |
//! | `wasOpen`        | `false`    |
//! | `detached`       | `false`    |
//! | `edge`           | `right`    |
//! | `contentType`    | `terminal` |
//! | `widthFraction`  | `0.3`      |
//! | `heightFraction` | `0.4`      |

use std::path::{Path, PathBuf};

use crate::geometry::{Edge, Fractions};
use crate::ini::{self, Ini};
use crate::panel::Panel;

/// The file.
pub fn file() -> PathBuf {
    ini::config_dir().join("sidebar.ini")
}

/// The remembered state.
#[derive(Clone, Debug, PartialEq)]
pub struct Saved {
    pub was_open: bool,
    pub detached: bool,
    pub edge: Edge,
    pub content: Panel,
    pub fractions: Fractions,
    /// The file as it was read, so a key this plugin does not know is written back.
    ini: Ini,
}

impl Default for Saved {
    fn default() -> Self {
        Self::from_ini(Ini::default())
    }
}

impl Saved {
    /// The state a file holds.
    pub fn from_ini(ini: Ini) -> Self {
        let fraction = |key: &str, default: f64| {
            ini.number(key)
                .filter(|value| *value > 0.0 && *value <= 1.0)
                .unwrap_or(default)
        };
        let defaults = Fractions::default();
        Self {
            was_open: ini.flag("wasOpen").unwrap_or(false),
            detached: ini.flag("detached").unwrap_or(false),
            edge: ini.get("edge").and_then(Edge::named).unwrap_or_default(),
            content: ini
                .get("contentType")
                .and_then(Panel::named)
                .unwrap_or(Panel::Terminal),
            fractions: Fractions {
                width: fraction("widthFraction", defaults.width),
                height: fraction("heightFraction", defaults.height),
            },
            ini,
        }
    }

    /// Reads `path`; a missing file is the defaults.
    pub fn load(path: &Path) -> Self {
        Self::from_ini(Ini::load(path))
    }

    /// The file's text.
    pub fn render(&self) -> String {
        self.to_ini().render()
    }

    fn to_ini(&self) -> Ini {
        let mut ini = self.ini.clone();
        ini.set_flag("wasOpen", self.was_open);
        ini.set_flag("detached", self.detached);
        ini.set("edge", self.edge.name());
        ini.set("contentType", self.content.id());
        ini.set_number("widthFraction", self.fractions.width);
        ini.set_number("heightFraction", self.fractions.height);
        ini
    }

    /// Writes the file.
    ///
    /// # Errors
    ///
    /// The file could not be written.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        self.to_ini().save(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_saved_is_the_qml_s_defaults() {
        let saved = Saved::default();
        assert!(!saved.was_open && !saved.detached);
        assert_eq!(saved.edge, Edge::Right);
        assert_eq!(saved.content, Panel::Terminal);
        assert_eq!(saved.fractions, Fractions::default());
    }

    #[test]
    fn what_the_qml_wrote_is_read() {
        let saved = Saved::from_ini(Ini::parse(
            "[General]\nwasOpen=true\nedge=top\ncontentType=notes\nwidthFraction=0.25\nheightFraction=0.5\nextra=1\n",
        ));
        assert!(saved.was_open);
        assert_eq!(saved.edge, Edge::Top);
        assert_eq!(saved.content, Panel::Notes);
        assert_eq!(saved.fractions.width, 0.25);
        assert!(saved.render().contains("extra=1"));
    }

    #[test]
    fn values_that_make_no_sense_are_the_defaults() {
        let saved = Saved::from_ini(Ini::parse(
            "[General]\nedge=bottom\ncontentType=gone\nwidthFraction=7\nheightFraction=-1\n",
        ));
        assert_eq!(saved.edge, Edge::Right);
        assert_eq!(saved.content, Panel::Terminal);
        assert_eq!(saved.fractions, Fractions::default());
    }

    #[test]
    fn a_save_reads_back() {
        let directory = tempfile::tempdir().expect("a directory");
        let path = directory.path().join("sidebar.ini");
        let saved = Saved {
            was_open: true,
            edge: Edge::Left,
            content: Panel::Media,
            fractions: Fractions {
                width: 0.2,
                ..Fractions::default()
            },
            ..Saved::default()
        };
        saved.save(&path).expect("saved");
        assert_eq!(Saved::load(&path).render(), saved.render());
        assert_eq!(Saved::load(&path).edge, Edge::Left);
    }
}
