//! What search knows of the dock: which applications are pinned.
//!
//! The dock plugin owns the pins (`bingux.dock.pin` asks it to change one); the saved list is in `bingux.toml`'s
//! `desktop.dock_apps.pinned_apps`, which the menu reads when it opens.

/// An application id as the pins compare it: without `.desktop`, in lower case.
fn identity(id: &str) -> String {
    id.strip_suffix(".desktop").unwrap_or(id).to_lowercase()
}

/// Whether `desktop_id` is among `pinned`.
pub fn is_in(pinned: &[String], desktop_id: &str) -> bool {
    let wanted = identity(desktop_id);
    pinned.iter().any(|pin| identity(pin) == wanted)
}

/// Whether the application is pinned to the dock now.
pub fn is_pinned(desktop_id: &str) -> bool {
    bingux_config::load()
        .ok()
        .and_then(|loaded| loaded.config.desktop.dock_apps)
        .is_some_and(|apps| is_in(&apps.pinned_apps, desktop_id))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pin_matches_with_or_without_the_suffix_and_in_any_case() {
        let pins = vec![
            "org.gnome.Nautilus".to_owned(),
            "firefox.desktop".to_owned(),
        ];
        assert!(is_in(&pins, "org.gnome.nautilus.desktop"));
        assert!(is_in(&pins, "firefox"));
        assert!(!is_in(&pins, "files.desktop"));
    }
}
