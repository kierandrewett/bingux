//! The INI files the sidebar keeps its state in (`sidebar.ini`, `sidebar-notes.ini`, `sidebar-tasks.ini`, `sidebar-system.ini`).
//!
//! They are the files Qt's `Settings` writes: one `[General]` section of `key=value` lines, a value that holds a quote, a
//! backslash, a comma, a semicolon or a line break written in double quotes with `\n`, `\"` and `\\` escapes. The QML shell
//! kept its state there, and the plugin reads and writes the same files, so a person moving between the two keeps their note,
//! their tasks and the size of their sidebar. A key the plugin does not know is kept as it is.

use std::io::Write;
use std::path::{Path, PathBuf};

/// The directory the shell's own files are in: `~/.config/bingux` (or under `XDG_CONFIG_HOME`).
pub fn config_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("XDG_CONFIG_HOME").filter(|dir| !dir.is_empty()) {
        return Path::new(&dir).join("bingux");
    }
    let home = std::env::var_os("HOME").unwrap_or_default();
    Path::new(&home).join(".config/bingux")
}

/// A file's `[General]` section.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Ini {
    /// Lines of other sections, and keys in order, kept as read.
    entries: Vec<(String, String)>,
    /// Text outside `[General]`, written back after it.
    other: String,
}

impl Ini {
    /// Reads `text`.
    pub fn parse(text: &str) -> Self {
        let mut ini = Self::default();
        let mut general = true;
        let mut lines = text.lines().peekable();
        while let Some(line) = lines.next() {
            let trimmed = line.trim();
            if let Some(section) = trimmed
                .strip_prefix('[')
                .and_then(|rest| rest.strip_suffix(']'))
            {
                general = section == "General" || section == "%General";
                if !general {
                    ini.other.push_str(line);
                    ini.other.push('\n');
                }
                continue;
            }
            if !general {
                ini.other.push_str(line);
                ini.other.push('\n');
                continue;
            }
            let Some((key, value)) = trimmed.split_once('=') else {
                continue;
            };
            let mut value = value.trim().to_owned();
            // A quoted value may continue over lines that Qt wrote with a trailing backslash; the writer here never does that.
            while value.starts_with('"') && !closed(&value) {
                match lines.next() {
                    Some(next) => {
                        value.push('\n');
                        value.push_str(next);
                    }
                    None => break,
                }
            }
            ini.entries.push((key.trim().to_owned(), unquote(&value)));
        }
        ini
    }

    /// A key's value.
    pub fn get(&self, key: &str) -> Option<&str> {
        self.entries
            .iter()
            .rev()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.as_str())
    }

    /// A key's value as a boolean (`true`, `false`).
    pub fn flag(&self, key: &str) -> Option<bool> {
        match self.get(key)? {
            "true" => Some(true),
            "false" => Some(false),
            _ => None,
        }
    }

    /// A key's value as a number.
    pub fn number(&self, key: &str) -> Option<f64> {
        self.get(key)?
            .parse()
            .ok()
            .filter(|number: &f64| number.is_finite())
    }

    /// Sets a key, keeping its place.
    pub fn set(&mut self, key: &str, value: impl Into<String>) {
        let value = value.into();
        match self.entries.iter_mut().find(|(name, _)| name == key) {
            Some((_, current)) => *current = value,
            None => self.entries.push((key.to_owned(), value)),
        }
    }

    /// Sets a boolean.
    pub fn set_flag(&mut self, key: &str, value: bool) {
        self.set(key, if value { "true" } else { "false" });
    }

    /// Sets a number the way Qt writes a real: the shortest text that reads back.
    pub fn set_number(&mut self, key: &str, value: f64) {
        self.set(key, format!("{value}"));
    }

    /// The file's text.
    pub fn render(&self) -> String {
        let mut text = String::from("[General]\n");
        for (key, value) in &self.entries {
            text.push_str(key);
            text.push('=');
            text.push_str(&quote(value));
            text.push('\n');
        }
        if !self.other.is_empty() {
            text.push('\n');
            text.push_str(&self.other);
        }
        text
    }

    /// Reads a file; a missing or unreadable one is empty.
    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path).map_or_else(|_| Self::default(), |text| Self::parse(&text))
    }

    /// Writes the file whole: to a name beside it, then over it, so a crash never leaves half a note.
    ///
    /// # Errors
    ///
    /// The directory or the file could not be written.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(directory) = path.parent() {
            std::fs::create_dir_all(directory)?;
        }
        let temporary = path.with_extension("ini.tmp");
        let mut file = std::fs::File::create(&temporary)?;
        file.write_all(self.render().as_bytes())?;
        file.sync_all()?;
        std::fs::rename(&temporary, path)
    }
}

/// Whether a value that starts with a quote has its closing quote.
fn closed(value: &str) -> bool {
    let mut escaped = false;
    for (index, c) in value.char_indices().skip(1) {
        if escaped {
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if c == '"' {
            return index + 1 == value.len() || value[index + 1..].trim().is_empty();
        }
    }
    false
}

fn quote(value: &str) -> String {
    let plain = !value.is_empty()
        && !value.starts_with(' ')
        && !value.ends_with(' ')
        && !value.starts_with('"')
        && !value.starts_with('@')
        && !value.contains(['"', '\\', ',', ';', '\n', '\r', '=', '\t']);
    if plain || value.is_empty() {
        return value.to_owned();
    }
    let mut quoted = String::from("\"");
    for c in value.chars() {
        match c {
            '"' => quoted.push_str("\\\""),
            '\\' => quoted.push_str("\\\\"),
            '\n' => quoted.push_str("\\n"),
            '\r' => quoted.push_str("\\r"),
            '\t' => quoted.push_str("\\t"),
            other => quoted.push(other),
        }
    }
    quoted.push('"');
    quoted
}

fn unquote(value: &str) -> String {
    let Some(inner) = value
        .strip_prefix('"')
        .and_then(|rest| rest.trim_end().strip_suffix('"'))
    else {
        return value.to_owned();
    };
    let mut text = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            text.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => text.push('\n'),
            Some('r') => text.push('\r'),
            Some('t') => text.push('\t'),
            Some('x') => {
                // Qt writes what is not ASCII as `\xNNNN`.
                let mut digits = String::new();
                for _ in 0..4 {
                    let mut ahead = chars.clone();
                    match ahead.next() {
                        Some(d) if d.is_ascii_hexdigit() => {
                            digits.push(d);
                            chars = ahead;
                        }
                        _ => break,
                    }
                }
                match u32::from_str_radix(&digits, 16)
                    .ok()
                    .and_then(char::from_u32)
                {
                    Some(c) => text.push(c),
                    None => text.push('x'),
                }
            }
            Some(other) => text.push(other),
            None => text.push('\\'),
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_read_and_write_in_qt_s_form() {
        let ini = Ini::parse("[General]\nwasOpen=true\nedge=right\nwidthFraction=0.35\n");
        assert_eq!(ini.flag("wasOpen"), Some(true));
        assert_eq!(ini.get("edge"), Some("right"));
        assert_eq!(ini.number("widthFraction"), Some(0.35));
        assert_eq!(ini.get("missing"), None);
        assert_eq!(
            ini.render(),
            "[General]\nwasOpen=true\nedge=right\nwidthFraction=0.35\n"
        );
    }

    #[test]
    fn a_value_with_quotes_and_line_breaks_is_quoted_and_comes_back() {
        let note = "# Title\n\nShe said \"hi\", then left; back\\slash";
        let mut ini = Ini::default();
        ini.set("note", note);
        let text = ini.render();
        assert!(text.contains("note=\"# Title\\n\\nShe said \\\"hi\\\""));
        assert_eq!(Ini::parse(&text).get("note"), Some(note));
    }

    #[test]
    fn a_json_array_survives() {
        let json = r#"[{"text":"Buy milk","done":false},{"text":"Ring Sam","done":true}]"#;
        let mut ini = Ini::default();
        ini.set("items", json);
        assert_eq!(Ini::parse(&ini.render()).get("items"), Some(json));
    }

    #[test]
    fn qt_s_hex_escapes_and_the_last_duplicate_win() {
        let ini = Ini::parse("[General]\nnote=\"caf\\xe9\\n\\x2603\"\nnote=\"second\"\n");
        assert_eq!(ini.get("note"), Some("second"));
        let ini = Ini::parse("[General]\nnote=\"caf\\xe9\\n\\x2603\"\n");
        assert_eq!(ini.get("note"), Some("café\n☃"));
    }

    #[test]
    fn other_sections_and_unknown_keys_are_kept() {
        let mut ini = Ini::parse("[General]\nkeep=me\n\n[Other]\nx=1\n");
        ini.set("new", "value");
        let text = ini.render();
        assert!(text.contains("keep=me") && text.contains("new=value"));
        assert!(text.contains("[Other]\nx=1"));
        assert_eq!(
            Ini::parse(&text).get("x"),
            None,
            "the other section is not General"
        );
    }

    #[test]
    fn saving_writes_the_whole_file_and_loading_reads_it() {
        let directory = tempfile::tempdir().expect("a directory");
        let path = directory.path().join("bingux/sidebar.ini");
        let mut ini = Ini::default();
        ini.set_flag("wasOpen", true);
        ini.set_number("widthFraction", 0.3);
        ini.save(&path).expect("saved");
        let loaded = Ini::load(&path);
        assert_eq!(loaded.flag("wasOpen"), Some(true));
        assert_eq!(loaded.number("widthFraction"), Some(0.3));
        assert!(!path.with_extension("ini.tmp").exists());
        assert_eq!(
            Ini::load(&directory.path().join("none.ini")),
            Ini::default()
        );
    }
}
