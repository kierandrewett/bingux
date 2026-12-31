//! The top bar's saved order of controls: the `order` key of `top-bar.ini` in the configuration directory, a Qt settings file the
//! Quickshell shell wrote when a person dragged a control (`shell.qml:861-865`).

use std::path::PathBuf;

use crate::config_dir;

/// Where the file is.
pub fn bar_order_path() -> PathBuf {
    config_dir().join("top-bar.ini")
}

/// The `order` key of a Qt settings file's `[General]` section: the controls' names joined by commas, quoted when Qt wrote them
/// so. An absent key is empty.
pub fn bar_order(ini: &str) -> String {
    let mut general = true;
    for line in ini.lines() {
        let line = line.trim();
        if let Some(section) = line
            .strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'))
        {
            general = section == "General";
        } else if general && let Some(value) = line.strip_prefix("order=") {
            return value.trim().trim_matches('"').to_owned();
        }
    }
    String::new()
}

/// The saved order, empty when there is no file or no key.
pub fn saved_bar_order() -> String {
    std::fs::read_to_string(bar_order_path())
        .map(|text| bar_order(&text))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bar_s_order_is_read_from_the_general_section_with_or_without_quotes() {
        assert_eq!(bar_order("[General]\norder=tray,capture\n"), "tray,capture");
        assert_eq!(
            bar_order("[General]\norder=\"tray,capture\"\n"),
            "tray,capture"
        );
        assert_eq!(bar_order("[Other]\norder=tray\n"), "");
        assert_eq!(bar_order(""), "");
    }
}
