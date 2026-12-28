//! The layouts and the last layout used, kept in `snapping.ini` of the shell's config directory (the file the QML shell's `Settings`
//! wrote: `layouts` as JSON, and `activeLayout`). Only `activeLayout` is written here; every other line stays as it is.

use std::path::{Path, PathBuf};

use crate::layouts::{self, Layout};

/// The directory the shell's own files are in: `~/.config/bingux` (or under `XDG_CONFIG_HOME`).
pub fn config_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("XDG_CONFIG_HOME").filter(|dir| !dir.is_empty()) {
        return Path::new(&dir).join("bingux");
    }
    let home = std::env::var_os("HOME").unwrap_or_default();
    Path::new(&home).join(".config/bingux")
}

/// The file.
pub fn path() -> PathBuf {
    config_dir().join("snapping.ini")
}

/// What the file says.
#[derive(Debug, PartialEq)]
pub struct Saved {
    /// The layouts, or the defaults when the file has none that are valid.
    pub layouts: Vec<Layout>,
    pub active: usize,
}

/// The value of `key` in the `[General]` section, unquoted as Qt writes it.
fn value(text: &str, key: &str) -> Option<String> {
    let mut general = true;
    let mut found = None;
    for line in text.lines() {
        let line = line.trim();
        if let Some(section) = line
            .strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'))
        {
            general = section == "General" || section == "%General";
            continue;
        }
        if !general {
            continue;
        }
        if let Some((name, value)) = line.split_once('=')
            && name.trim() == key
        {
            found = Some(unquote(value.trim()));
        }
    }
    found
}

/// A value Qt wrote: in double quotes with `\"`, `\\` and `\n` escapes when it holds a quote, a backslash, a comma or a semicolon.
fn unquote(value: &str) -> String {
    let Some(inner) = value
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
    else {
        return value.to_owned();
    };
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some(other) => out.push(other),
            None => out.push('\\'),
        }
    }
    out
}

/// Reads the file's text.
pub fn parse(text: &str) -> Saved {
    let layouts = value(text, "layouts")
        .and_then(|json| layouts::parse(&json))
        .unwrap_or_else(layouts::defaults);
    let active = value(text, "activeLayout")
        .and_then(|number| number.parse::<usize>().ok())
        .unwrap_or(0)
        .min(layouts.len() - 1);
    Saved { layouts, active }
}

/// Reads the file; a missing or unreadable one is the defaults.
pub fn load(path: &Path) -> Saved {
    parse(&std::fs::read_to_string(path).unwrap_or_default())
}

/// The file's text with `activeLayout` set to `active`, every other line as it was.
pub fn with_active(text: &str, active: usize) -> String {
    let line = format!("activeLayout={active}");
    let mut general = true;
    let mut seen_general = false;
    let mut done = false;
    let mut out = Vec::new();
    for raw in text.lines() {
        let trimmed = raw.trim();
        if let Some(section) = trimmed
            .strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'))
        {
            // Leaving `[General]` without the key: it goes at the end of the section.
            if general && seen_general && !done {
                out.push(line.clone());
                done = true;
            }
            general = section == "General" || section == "%General";
            seen_general |= general;
        } else if general
            && trimmed
                .split_once('=')
                .is_some_and(|(name, _)| name.trim() == "activeLayout")
        {
            if !done {
                out.push(line.clone());
                done = true;
            }
            continue;
        }
        out.push(raw.to_owned());
    }
    if !done {
        if !seen_general {
            out.insert(0, "[General]".to_owned());
        }
        // The key ends the `[General]` section: before the first other section, else at the end.
        let at = out
            .iter()
            .enumerate()
            .skip(1)
            .find(|(_, line)| line.trim().starts_with('['))
            .map_or(out.len(), |(at, _)| at);
        out.insert(at, line);
    }
    let mut text = out.join("\n");
    text.push('\n');
    text
}

/// Writes `activeLayout`: to a name beside the file, then over it, so a crash never leaves half a file.
///
/// # Errors
///
/// The directory or the file cannot be written.
pub fn save_active(path: &Path, active: usize) -> std::io::Result<()> {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let next = with_active(&text, active);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let beside = path.with_extension("ini.new");
    std::fs::write(&beside, next)?;
    std::fs::rename(&beside, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_with_no_layouts_is_the_defaults_and_the_first_layout() {
        let saved = parse("");
        assert_eq!(saved.layouts, layouts::defaults());
        assert_eq!(saved.active, 0);
    }

    #[test]
    fn layouts_and_the_active_one_are_read_as_qt_wrote_them() {
        let text = "[General]\nactiveLayout=1\nlayouts=\"[{\\\"id\\\":\\\"One\\\",\\\"tiles\\\":[{\\\"x\\\":0,\\\"y\\\":0,\\\"width\\\":1,\\\"height\\\":1}]},{\\\"id\\\":\\\"Two\\\",\\\"tiles\\\":[{\\\"x\\\":0,\\\"y\\\":0,\\\"width\\\":0.5,\\\"height\\\":1}]}]\"\n";
        let saved = parse(text);
        assert_eq!(saved.layouts.len(), 2);
        assert_eq!(saved.layouts[1].id, "Two");
        assert_eq!(saved.active, 1);
    }

    #[test]
    fn an_active_layout_past_the_last_is_the_last_and_bad_layouts_are_the_defaults() {
        assert_eq!(parse("[General]\nactiveLayout=99\n").active, 4);
        assert_eq!(
            parse("[General]\nlayouts=nonsense\n").layouts,
            layouts::defaults()
        );
    }

    #[test]
    fn the_active_layout_is_written_in_place_and_other_lines_stay() {
        let text = "[General]\nlayouts=x\nactiveLayout=2\ninnerGap=8\n[Other]\nactiveLayout=7\n";
        let next = with_active(text, 4);
        assert_eq!(
            next,
            "[General]\nlayouts=x\nactiveLayout=4\ninnerGap=8\n[Other]\nactiveLayout=7\n"
        );
        assert_eq!(parse(&next).active, 4);
    }

    #[test]
    fn a_file_without_the_key_gets_it_at_the_end_of_its_general_section() {
        assert_eq!(
            with_active("[General]\ninnerGap=8\n[Other]\na=b\n", 3),
            "[General]\ninnerGap=8\nactiveLayout=3\n[Other]\na=b\n"
        );
        assert_eq!(with_active("", 1), "[General]\nactiveLayout=1\n");
        assert_eq!(with_active("[General]\n", 2), "[General]\nactiveLayout=2\n");
    }
}
