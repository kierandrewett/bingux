//! The dock's own state file, `gnoblin/dock.ini` in the user's configuration directory (`Dock.qml:728-749`).
//!
//! While `desktop.dock_apps` is not saved in `bingux.toml`, the pins and the order live here, as the QML's `Settings` object kept
//! them: `[dock]` with four lists. `pinnedApps` and `unpinnedApps` are the additions and the removals made on top of the
//! defaults, `order` the saved order of the tiles, `observedOrder` the order the dock last showed (so it comes back in the same
//! order). A list is the Qt settings format's: the elements joined by a comma and a space, quoted when they hold a comma, a
//! quote, a backslash or a line break, and `@Invalid()` for an empty list. Any other line of the file is kept as it is.

use std::path::PathBuf;

/// The four lists of the `[dock]` section.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DockState {
    pub order: Vec<String>,
    pub pinned: Vec<String>,
    pub unpinned: Vec<String>,
    pub observed: Vec<String>,
}

/// The empty list's spelling.
const EMPTY: &str = "@Invalid()";

/// Where the file is: `$XDG_CONFIG_HOME/gnoblin/dock.ini`, else `$HOME/.config/gnoblin/dock.ini`.
pub fn path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .filter(|value| !value.is_empty())
                .map(|home| PathBuf::from(home).join(".config"))
        })?;
    Some(base.join("gnoblin").join("dock.ini"))
}

/// Reads a value of the file's list format.
pub fn parse_list(value: &str) -> Vec<String> {
    let value = value.trim();
    if value.is_empty() || value.starts_with('@') {
        return Vec::new();
    }
    let mut items = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    let mut chars = value.chars();
    let mut any = false;
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                quoted = !quoted;
                any = true;
            }
            '\\' => match chars.next() {
                Some('n') => current.push('\n'),
                Some('t') => current.push('\t'),
                Some(other) => current.push(other),
                None => {}
            },
            ',' if !quoted => {
                items.push(std::mem::take(&mut current).trim().to_owned());
                any = true;
            }
            other => current.push(other),
        }
    }
    if any || !current.is_empty() {
        items.push(current.trim().to_owned());
    }
    items.retain(|item| !item.is_empty());
    items
}

/// Writes a list in the file's format.
pub fn render_list(items: &[String]) -> String {
    if items.is_empty() {
        return EMPTY.to_owned();
    }
    items
        .iter()
        .map(|item| {
            if item.contains([',', '"', '\\', '\n', '\t']) || item.starts_with(char::is_whitespace)
            {
                let escaped = item
                    .replace('\\', "\\\\")
                    .replace('"', "\\\"")
                    .replace('\n', "\\n")
                    .replace('\t', "\\t");
                format!("\"{escaped}\"")
            } else {
                item.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

impl DockState {
    /// The state `text` holds; a missing section or key is an empty list.
    pub fn parse(text: &str) -> Self {
        let mut state = Self::default();
        let mut inside = false;
        for line in text.lines() {
            let line = line.trim();
            if let Some(section) = line
                .strip_prefix('[')
                .and_then(|rest| rest.strip_suffix(']'))
            {
                inside = section == "dock";
                continue;
            }
            if !inside {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let list = parse_list(value);
            match key.trim() {
                "order" => state.order = list,
                "pinnedApps" => state.pinned = list,
                "unpinnedApps" => state.unpinned = list,
                "observedOrder" => state.observed = list,
                _ => {}
            }
        }
        state
    }

    /// The file `previous` would be with this state in its `[dock]` section: the other sections and keys are kept, the four keys
    /// are written in the order Qt writes them.
    pub fn render(&self, previous: &str) -> String {
        let keys: [(&str, String); 4] = [
            ("observedOrder", render_list(&self.observed)),
            ("order", render_list(&self.order)),
            ("pinnedApps", render_list(&self.pinned)),
            ("unpinnedApps", render_list(&self.unpinned)),
        ];
        let mut out = String::new();
        let mut inside = false;
        let mut seen = false;
        let flush = |out: &mut String| {
            for (key, value) in &keys {
                out.push_str(&format!("{key}={value}\n"));
            }
        };
        for line in previous.lines() {
            let trimmed = line.trim();
            if let Some(section) = trimmed
                .strip_prefix('[')
                .and_then(|rest| rest.strip_suffix(']'))
            {
                if inside {
                    flush(&mut out);
                    inside = false;
                }
                if section == "dock" {
                    inside = true;
                    seen = true;
                }
                out.push_str(line);
                out.push('\n');
                continue;
            }
            if inside {
                let key = trimmed.split_once('=').map_or("", |(key, _)| key.trim());
                if keys.iter().any(|(name, _)| *name == key) {
                    continue;
                }
            }
            out.push_str(line);
            out.push('\n');
        }
        if inside {
            flush(&mut out);
        } else if !seen {
            if !out.is_empty() && !out.ends_with("\n\n") {
                out.push('\n');
            }
            out.push_str("[dock]\n");
            flush(&mut out);
        }
        out
    }

    /// Reads the file; no file, or one that cannot be read, is an empty state.
    pub fn read() -> Self {
        path()
            .and_then(|path| std::fs::read_to_string(path).ok())
            .map(|text| Self::parse(&text))
            .unwrap_or_default()
    }

    /// Writes the state into the file, keeping what else it holds.
    ///
    /// # Errors
    ///
    /// The directory or the file could not be written.
    pub fn write(&self) -> std::io::Result<()> {
        let Some(path) = path() else {
            return Err(std::io::Error::other("no configuration directory"));
        };
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let previous = std::fs::read_to_string(&path).unwrap_or_default();
        let text = self.render(&previous);
        let temporary = path.with_extension("ini.tmp");
        std::fs::write(&temporary, text)?;
        std::fs::rename(&temporary, &path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| (*item).to_owned()).collect()
    }

    #[test]
    fn the_files_the_qml_wrote_are_read() {
        let text = "[dock]\nobservedOrder=files, settings, terminal, folder:util1\norder=@Invalid()\npinnedApps=@Invalid()\nunpinnedApps=@Invalid()\n";
        let state = DockState::parse(text);
        assert_eq!(
            state.observed,
            list(&["files", "settings", "terminal", "folder:util1"])
        );
        assert!(state.order.is_empty() && state.pinned.is_empty() && state.unpinned.is_empty());
    }

    #[test]
    fn a_list_round_trips_through_quotes_and_commas() {
        let items = list(&["a", "b, c", "d\"e", "f\\g"]);
        assert_eq!(parse_list(&render_list(&items)), items);
        assert_eq!(render_list(&[]), "@Invalid()");
        assert_eq!(parse_list("one"), list(&["one"]));
    }

    #[test]
    fn writing_replaces_the_four_keys_and_keeps_the_rest() {
        let previous =
            "[General]\nx=1\n\n[dock]\nextra=2\norder=old\npinnedApps=@Invalid()\n\n[other]\ny=3\n";
        let state = DockState {
            order: list(&["a", "b"]),
            pinned: list(&["a"]),
            unpinned: Vec::new(),
            observed: list(&["b", "a"]),
        };
        let text = state.render(previous);
        assert!(text.contains("[General]\nx=1\n"));
        assert!(text.contains("extra=2\n"));
        assert!(text.contains("[other]\ny=3\n"));
        assert!(!text.contains("order=old"));
        assert_eq!(DockState::parse(&text), state);
        // The key order is Qt's.
        let at = |key: &str| text.find(&format!("\n{key}=")).unwrap_or(usize::MAX);
        assert!(
            at("observedOrder") < at("order")
                && at("order") < at("pinnedApps")
                && at("pinnedApps") < at("unpinnedApps")
        );
    }

    #[test]
    fn a_file_with_no_dock_section_gets_one() {
        let state = DockState {
            order: list(&["a"]),
            ..DockState::default()
        };
        let text = state.render("");
        assert_eq!(DockState::parse(&text), state);
        assert!(text.starts_with("[dock]\n"));
    }
}
