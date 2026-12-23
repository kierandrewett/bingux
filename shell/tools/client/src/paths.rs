//! Where a capture is saved and what it is called (`capture_backend.py:reserve_output`).

use std::collections::hash_map::RandomState;
use std::fs::OpenOptions;
use std::hash::{BuildHasher, Hasher};
use std::path::{Path, PathBuf};

use crate::request::{Format, Kind};

/// The folder `$XDG_CONFIG_HOME/user-dirs.dirs` names for `key` (`PICTURES`, `VIDEOS`), if it names one.
pub fn user_dir(key: &str, config_home: &Path, home: &Path) -> Option<PathBuf> {
    let text = std::fs::read_to_string(config_home.join("user-dirs.dirs")).ok()?;
    parse_user_dir(&text, key, home)
}

fn parse_user_dir(text: &str, key: &str, home: &Path) -> Option<PathBuf> {
    let name = format!("XDG_{key}_DIR=");
    let value = text
        .lines()
        .map(str::trim)
        .find_map(|line| line.strip_prefix(&name))?
        .trim_matches('"');
    let path = match value.strip_prefix("$HOME") {
        Some(rest) => home.join(rest.trim_start_matches('/')),
        None => PathBuf::from(value),
    };
    (path.is_absolute() && path != home).then_some(path)
}

fn home() -> PathBuf {
    std::env::var_os("HOME").map_or_else(|| PathBuf::from("/"), PathBuf::from)
}

fn config_home() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .unwrap_or_else(|| home().join(".config"))
}

/// The folder a capture of `kind` goes to: `directory` when the preferences name one, else `Screenshots` in the Pictures folder or
/// `Recordings` in the Videos folder.
pub fn folder(kind: Kind, directory: &str) -> Result<PathBuf, String> {
    let directory = directory.trim();
    let folder = if directory.is_empty() {
        let (key, fallback, name) = match kind {
            Kind::Screenshot => ("PICTURES", "Pictures", "Screenshots"),
            Kind::Recording => ("VIDEOS", "Videos", "Recordings"),
        };
        let home = home();
        user_dir(key, &config_home(), &home)
            .unwrap_or_else(|| home.join(fallback))
            .join(name)
    } else {
        let expanded = match directory.strip_prefix("~/") {
            Some(rest) => home().join(rest),
            None => PathBuf::from(directory),
        };
        if !expanded.is_absolute() {
            return Err("Save folder must be an absolute path".to_owned());
        }
        expanded
    };
    std::fs::create_dir_all(&folder)
        .map_err(|error| format!("Could not make the folder {}: {error}", folder.display()))?;
    Ok(folder)
}

fn random() -> u32 {
    #[allow(clippy::cast_possible_truncation)]
    let value = RandomState::new().build_hasher().finish() as u32;
    value & 0x00ff_ffff
}

/// What a capture is called: `Screenshot 2026-12-23 01-45-56-1a2b3c.png`.
pub fn file_name(kind: Kind, format: Format, when: &str, suffix: u32) -> String {
    let (title, extension) = match kind {
        Kind::Screenshot => ("Screenshot", format.extension()),
        Kind::Recording => ("Recording", "mp4"),
    };
    format!("{title} {when}-{suffix:06x}.{extension}")
}

/// The local time as the names write it.
pub fn now() -> String {
    jiff::Zoned::now().strftime("%Y-%m-%d %H-%M-%S").to_string()
}

/// Where a capture ends up, and the hidden file it is written to first, so a half-written one never has its final name.
pub struct Output {
    pub final_path: PathBuf,
    pub temporary: PathBuf,
}

/// Makes the two files' names and creates the temporary one.
pub fn reserve(
    kind: Kind,
    format: Format,
    directory: &str,
    portal: bool,
) -> Result<Output, String> {
    let extension = match kind {
        Kind::Screenshot => format.extension(),
        Kind::Recording => "mp4",
    };
    let (folder, final_path) = if portal {
        // A request that wants a private PNG: the same place as Gnoblin's own portal screenshots.
        let folder = std::env::temp_dir();
        let path = folder.join(format!("bingux-screenshot-{:06x}.png", random()));
        (folder, path)
    } else {
        let folder = folder(kind, directory)?;
        let path = folder.join(file_name(kind, format, &now(), random()));
        (folder, path)
    };
    use std::os::unix::fs::OpenOptionsExt;
    // A capture a request asked for is a private picture: only its owner reads it, as Gnoblin's own portal screenshots are made
    // (the mode is cut by the umask, never widened by it).
    let mode = if portal { 0o600 } else { 0o666 };
    for _ in 0..16 {
        let temporary = folder.join(format!(".bingux-capture-{:06x}.{extension}", random()));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(mode)
            .open(&temporary)
        {
            Ok(_) => {
                return Ok(Output {
                    final_path,
                    temporary,
                });
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => {
                return Err(format!("Could not write in {}: {error}", folder.display()));
            }
        }
    }
    Err(format!("Could not name a file in {}", folder.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pictures_folder_is_read_from_the_user_dirs_file() {
        let text = "# comment\nXDG_DESKTOP_DIR=\"$HOME/Desktop\"\nXDG_PICTURES_DIR=\"$HOME/Bilder\"\nXDG_VIDEOS_DIR=\"/mnt/films\"\n";
        let home = Path::new("/home/ada");
        assert_eq!(
            parse_user_dir(text, "PICTURES", home),
            Some(PathBuf::from("/home/ada/Bilder"))
        );
        assert_eq!(
            parse_user_dir(text, "VIDEOS", home),
            Some(PathBuf::from("/mnt/films"))
        );
        assert_eq!(parse_user_dir(text, "MUSIC", home), None);
    }

    #[test]
    fn a_folder_the_file_sets_to_the_home_folder_is_not_used() {
        let home = Path::new("/home/ada");
        assert_eq!(
            parse_user_dir("XDG_PICTURES_DIR=\"$HOME/\"\n", "PICTURES", home),
            None
        );
    }

    #[test]
    fn a_name_has_the_kind_the_time_and_a_suffix() {
        assert_eq!(
            file_name(
                Kind::Screenshot,
                Format::Png,
                "2026-12-23 01-45-56",
                0x1a2b3c
            ),
            "Screenshot 2026-12-23 01-45-56-1a2b3c.png"
        );
        assert_eq!(
            file_name(Kind::Screenshot, Format::Jpeg, "2026-12-23 01-45-56", 1),
            "Screenshot 2026-12-23 01-45-56-000001.jpg"
        );
        assert_eq!(
            file_name(Kind::Recording, Format::Png, "2026-12-23 01-45-56", 2),
            "Recording 2026-12-23 01-45-56-000002.mp4"
        );
    }

    #[test]
    fn the_file_a_portal_request_is_written_to_is_private_to_its_owner() {
        use std::os::unix::fs::PermissionsExt;
        let own = reserve(Kind::Screenshot, Format::Png, "", true).expect("a file");
        let mode = std::fs::metadata(&own.temporary)
            .expect("the file exists")
            .permissions()
            .mode();
        let _ = std::fs::remove_file(&own.temporary);
        assert_eq!(mode & 0o777, 0o600, "{mode:o}");
        assert!(own.final_path.starts_with(std::env::temp_dir()));
    }

    #[test]
    fn a_relative_save_folder_is_refused() {
        assert_eq!(
            folder(Kind::Screenshot, "shots").unwrap_err(),
            "Save folder must be an absolute path"
        );
    }
}
