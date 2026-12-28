//! The monitors the readout shows, kept in `~/.config/bingux/monitors.ini` (`SystemMetrics.qml`, `Settings`).
//!
//! The file is the INI Qt's `Settings` writes: a `[General]` section with one `name=true|false` line for each of the nine
//! monitors. A name that is missing keeps its default (processor and memory on, the rest off), and the last monitor on stays
//! on, as the QML refuses to switch it off.

use std::path::{Path, PathBuf};

use crate::monitor::{DEFAULT_MONITORS, Monitor};

/// Where the choices are kept for the home directory `home`.
pub fn location(home: &str) -> PathBuf {
    Path::new(home).join(".config/bingux/monitors.ini")
}

/// The monitors the file chooses, in `Monitor::ALL` order. A missing or unreadable file is the defaults.
pub fn read(text: &str) -> Vec<Monitor> {
    let mut chosen = DEFAULT_MONITORS.to_vec();
    let mut general = true;
    for line in text.lines().map(str::trim) {
        if let Some(section) = line
            .strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'))
        {
            general = section == "General";
            continue;
        }
        let Some((name, value)) = line.split_once('=') else {
            continue;
        };
        let (Some(monitor), true) = (Monitor::named(name.trim()), general) else {
            continue;
        };
        chosen.retain(|shown| *shown != monitor);
        if value.trim() == "true" {
            chosen.push(monitor);
        }
    }
    if chosen.is_empty() {
        chosen = DEFAULT_MONITORS.to_vec();
    }
    Monitor::ALL
        .into_iter()
        .filter(|monitor| chosen.contains(monitor))
        .collect()
}

/// The file's text for the monitors shown.
pub fn write(shown: &[Monitor]) -> String {
    let mut text = String::from("[General]\n");
    for monitor in Monitor::ALL {
        text.push_str(&format!(
            "{}={}\n",
            monitor.name(),
            shown.contains(&monitor)
        ));
    }
    text
}

/// Reads the choices from `path`.
pub fn load(path: &Path) -> Vec<Monitor> {
    std::fs::read_to_string(path).map_or_else(|_| DEFAULT_MONITORS.to_vec(), |text| read(&text))
}

/// Saves the choices to `path`, making its directory.
///
/// # Errors
///
/// The directory or the file could not be written.
pub fn save(path: &Path, shown: &[Monitor]) -> std::io::Result<()> {
    if let Some(directory) = path.parent() {
        std::fs::create_dir_all(directory)?;
    }
    std::fs::write(path, write(shown))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_file_means_processor_and_memory() {
        assert_eq!(read(""), [Monitor::Cpu, Monitor::Memory]);
    }

    #[test]
    fn a_key_in_the_general_section_switches_a_monitor() {
        let text = "[General]\ncpu=false\nreceive=true\nswap=true\n";
        assert_eq!(
            read(text),
            [Monitor::Memory, Monitor::Receive, Monitor::Swap]
        );
    }

    #[test]
    fn other_sections_and_unknown_keys_are_ignored() {
        let text = "[Other]\nreceive=true\n[General]\nbogus=true\nsend = true\n";
        assert_eq!(read(text), [Monitor::Cpu, Monitor::Memory, Monitor::Send]);
    }

    #[test]
    fn a_file_that_switches_everything_off_is_the_defaults() {
        assert_eq!(
            read("[General]\ncpu=false\nmemory=false\n"),
            [Monitor::Cpu, Monitor::Memory]
        );
    }

    #[test]
    fn what_is_written_reads_back_and_is_saved_where_asked() {
        let shown = [Monitor::Cpu, Monitor::Load, Monitor::DiskWrite];
        assert_eq!(read(&write(&shown)), shown);
        let directory = tempfile::tempdir().expect("a directory");
        let path = location(directory.path().to_str().expect("utf-8"));
        save(&path, &shown).expect("saved");
        assert_eq!(load(&path), shown);
    }
}
