//! Which folder is the desktop, and what is put in it.
//!
//! The desktop is the XDG user directory `DESKTOP`: what `xdg-user-dir DESKTOP` prints, read here from `user-dirs.dirs` without
//! starting a program on the plugin's thread, and `~/Desktop` when the file does not name one. The block's `folder` and
//! `BINGUX_DESKTOP_DIR` name another.

use std::path::{Path, PathBuf};

use bingux_ui::platform::apps::{Dirs, find_entry};

use crate::config::Config;

/// The desktop folder for `config`, with `env` read for `HOME` and `XDG_CONFIG_HOME`.
pub fn desktop_folder(config: &Config, env: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    if let Some(folder) = config
        .folder_override
        .clone()
        .or_else(|| config.folder.clone())
    {
        return Some(folder);
    }
    let home = env("HOME").filter(|home| home.starts_with('/'))?;
    let config_home = env("XDG_CONFIG_HOME")
        .filter(|path| path.starts_with('/'))
        .unwrap_or_else(|| format!("{home}/.config"));
    let named = std::fs::read_to_string(Path::new(&config_home).join("user-dirs.dirs"))
        .ok()
        .and_then(|text| user_dir(&text, "DESKTOP", &home));
    Some(named.unwrap_or_else(|| PathBuf::from(home).join("Desktop")))
}

/// The folder `user-dirs.dirs` gives `name` (`DESKTOP`), with `$HOME` expanded. The home folder itself is no answer: the
/// specification says a user directory set to `$HOME` is unset.
pub fn user_dir(text: &str, name: &str, home: &str) -> Option<PathBuf> {
    let key = format!("XDG_{name}_DIR=");
    let value = text
        .lines()
        .map(str::trim)
        .find_map(|line| line.strip_prefix(&key))?
        .trim_matches('"');
    let path = match value.strip_prefix("$HOME") {
        Some(rest) => format!("{home}{rest}"),
        None => value.to_owned(),
    };
    (path.starts_with('/') && path.trim_end_matches('/') != home.trim_end_matches('/'))
        .then(|| PathBuf::from(path))
}

/// Writes the launcher of the installed application `desktop_id` into `folder`, as a copy of its desktop file under the same name,
/// and returns where it is. An application that already has a launcher there keeps it. `None` when the application is not
/// installed or the file cannot be written; the second value says why.
pub fn write_launcher(folder: &Path, desktop_id: &str) -> Result<PathBuf, String> {
    if desktop_id.contains('/') || !desktop_id.ends_with(".desktop") {
        return Err(format!("`{desktop_id}` is not a desktop file id"));
    }
    let target = folder.join(desktop_id);
    if target.exists() {
        return Ok(target);
    }
    let source = find_entry(&Dirs::from_env(), desktop_id)
        .and_then(|entry| entry.path)
        .ok_or_else(|| format!("`{desktop_id}` is not installed"))?;
    let text = std::fs::read_to_string(&source)
        .map_err(|error| format!("{} could not be read: {error}", source.display()))?;
    std::fs::create_dir_all(folder)
        .map_err(|error| format!("{} could not be made: {error}", folder.display()))?;
    // Written beside the launcher and renamed, so the folder's watcher never lists half a file.
    let partial = folder.join(format!(".{desktop_id}.part"));
    std::fs::write(&partial, text)
        .and_then(|()| {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&partial, std::fs::Permissions::from_mode(0o755))
        })
        .and_then(|()| std::fs::rename(&partial, &target))
        .map_err(|error| format!("{} could not be written: {error}", target.display()))?;
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_desktop_is_what_user_dirs_says_with_home_expanded() {
        let text =
            "# comment\nXDG_DOCUMENTS_DIR=\"$HOME/Docs\"\nXDG_DESKTOP_DIR=\"$HOME/Bureau\"\n";
        assert_eq!(
            user_dir(text, "DESKTOP", "/home/u"),
            Some(PathBuf::from("/home/u/Bureau"))
        );
        assert_eq!(
            user_dir("XDG_DESKTOP_DIR=\"/data/desk\"\n", "DESKTOP", "/home/u"),
            Some(PathBuf::from("/data/desk"))
        );
    }

    #[test]
    fn a_desktop_set_to_home_is_unset() {
        assert_eq!(
            user_dir("XDG_DESKTOP_DIR=\"$HOME\"\n", "DESKTOP", "/home/u"),
            None
        );
        assert_eq!(
            user_dir("XDG_MUSIC_DIR=\"$HOME/m\"\n", "DESKTOP", "/home/u"),
            None
        );
    }

    #[test]
    fn without_user_dirs_the_desktop_is_home_desktop_and_a_config_names_another() {
        let home = tempfile::tempdir().unwrap();
        let env = {
            let home = home.path().display().to_string();
            move |name: &str| (name == "HOME").then(|| home.clone())
        };
        assert_eq!(
            desktop_folder(&Config::default(), &env),
            Some(home.path().join("Desktop"))
        );
        let config = Config {
            folder: Some(PathBuf::from("/a")),
            folder_override: Some(PathBuf::from("/b")),
            ..Config::default()
        };
        assert_eq!(desktop_folder(&config, &env), Some(PathBuf::from("/b")));
    }

    #[test]
    fn a_launcher_id_that_is_a_path_is_refused() {
        let folder = tempfile::tempdir().unwrap();
        assert!(write_launcher(folder.path(), "../x.desktop").is_err());
        assert!(write_launcher(folder.path(), "x.txt").is_err());
    }
}
