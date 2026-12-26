//! Installed Steam games, and which window or desktop entry is one (`steam-games.py`, `SteamApplications.js`).
//!
//! The QML read the installed games with a program, `steam-games.py`, at start-up, every five minutes and when the installed
//! applications changed, and used them to give a Steam game's window a name, an icon and a launch command when it has no desktop
//! entry of its own, or an icon from Steam's cache when its shortcut has none. Here the same reading is [`installed_games`], done on a
//! worker (it walks the Steam libraries' manifests and cached icons, so it never runs on the plugin thread), and the matching is
//! [`Games`] and the functions beside it.
//!
//! Nothing here contacts Steam: a game is an `appmanifest_<id>.acf` file of a library, its icon a file Steam cached.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// A game Steam has installed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Game {
    /// Steam's app id, digits.
    pub app_id: String,
    pub name: String,
    /// A `file://` URI of the game's icon from Steam's cache or the icon theme; empty when Steam cached none.
    pub icon: String,
}

/// Where the games are looked for (`steam_roots`, `installed_games` of `steam-games.py`).
#[derive(Clone, Debug)]
pub struct Dirs {
    pub home: PathBuf,
    pub data_home: PathBuf,
    /// `STEAM_DIR` and `STEAM_COMPAT_CLIENT_INSTALL_PATH`.
    pub from_env: Vec<String>,
}

impl Dirs {
    pub fn from_env() -> Self {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_default();
        let data_home = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".local/share"));
        let var = |name: &str| std::env::var(name).unwrap_or_default();
        Self {
            home,
            data_home,
            from_env: vec![var("STEAM_DIR"), var("STEAM_COMPAT_CLIENT_INSTALL_PATH")],
        }
    }

    fn roots(&self) -> Vec<PathBuf> {
        let mut candidates: Vec<PathBuf> = self
            .from_env
            .iter()
            .filter(|path| !path.is_empty())
            .map(PathBuf::from)
            .collect();
        candidates.extend([
            self.data_home.join("Steam"),
            self.home.join(".steam/steam"),
            self.home.join(".steam/root"),
            self.home.join(".steam/debian-installation"),
            self.home
                .join(".var/app/com.valvesoftware.Steam/.local/share/Steam"),
            self.home
                .join(".var/app/com.valvesoftware.Steam/data/Steam"),
        ]);
        let mut seen = HashSet::new();
        let mut roots = Vec::new();
        for candidate in candidates {
            let Ok(path) = candidate.canonicalize() else {
                continue;
            };
            if path.join("steamapps").is_dir() && seen.insert(path.clone()) {
                roots.push(path);
            }
        }
        roots
    }

    fn icon_roots(&self) -> Vec<PathBuf> {
        vec![
            self.data_home.join("icons"),
            self.home.join(".local/share/icons"),
            self.home
                .join(".var/app/com.valvesoftware.Steam/.local/share/icons"),
            self.home
                .join(".var/app/com.valvesoftware.Steam/data/icons"),
            self.home.join(".local/share/flatpak/exports/share/icons"),
            PathBuf::from("/usr/share/icons"),
        ]
    }
}

enum Token {
    Text(String),
    Open,
    Close,
}

/// The tokens of a Valve text file: quoted strings (with `\` escapes) and braces.
fn tokens(text: &str) -> Vec<Token> {
    let mut out = Vec::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            '{' => out.push(Token::Open),
            '}' => out.push(Token::Close),
            '"' => {
                let mut value = String::new();
                while let Some(c) = chars.next() {
                    match c {
                        '\\' => {
                            if let Some(next) = chars.next() {
                                value.push(next);
                            }
                        }
                        '"' => break,
                        c => value.push(c),
                    }
                }
                out.push(Token::Text(value));
            }
            _ => {}
        }
    }
    out
}

/// The `"key" "value"` pairs of a file's outermost section (`top_level_fields`).
fn top_level_fields(text: &str) -> Vec<(String, String)> {
    let mut fields = Vec::new();
    let mut depth = 0_usize;
    let mut pending: Option<String> = None;
    for token in tokens(text) {
        match token {
            Token::Open => {
                depth += 1;
                pending = None;
            }
            Token::Close => {
                depth = depth.saturating_sub(1);
                pending = None;
            }
            Token::Text(value) if depth == 1 => match pending.take() {
                None => pending = Some(value),
                Some(key) => fields.push((key, value)),
            },
            Token::Text(_) => {}
        }
    }
    fields
}

/// The library paths `libraryfolders.vdf` lists (`"path" "…"`, any case of the key).
fn library_paths(text: &str) -> Vec<String> {
    let tokens = tokens(text);
    let mut paths = Vec::new();
    for pair in tokens.windows(2) {
        if let [Token::Text(key), Token::Text(value)] = pair
            && key.eq_ignore_ascii_case("path")
        {
            paths.push(value.clone());
        }
    }
    paths
}

fn libraries(roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut libraries = Vec::new();
    let mut seen = HashSet::new();
    let mut add = |path: &Path, libraries: &mut Vec<PathBuf>| {
        if let Ok(resolved) = path.canonicalize()
            && resolved.join("steamapps").is_dir()
            && seen.insert(resolved.clone())
        {
            libraries.push(resolved);
        }
    };
    for root in roots {
        add(root, &mut libraries);
        let Ok(text) = std::fs::read(root.join("steamapps/libraryfolders.vdf")) else {
            continue;
        };
        for path in library_paths(&String::from_utf8_lossy(&text)) {
            add(Path::new(&path), &mut libraries);
        }
    }
    libraries
}

fn file_uri(path: &Path) -> String {
    let mut uri = String::from("file://");
    for byte in path.to_string_lossy().bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b'.' | b'_' | b'~' | b'-' => {
                uri.push(char::from(byte));
            }
            other => uri.push_str(&format!("%{other:02X}")),
        }
    }
    uri
}

fn jpeg_size(path: &Path) -> Option<(u32, u32)> {
    use std::io::Read;
    let mut data = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(131_072)
        .read_to_end(&mut data)
        .ok()?;
    if !data.starts_with(&[0xFF, 0xD8]) {
        return None;
    }
    let mut index = 2;
    while index + 9 < data.len() {
        if data[index] != 0xFF {
            index += 1;
            continue;
        }
        while index < data.len() && data[index] == 0xFF {
            index += 1;
        }
        if index >= data.len() {
            break;
        }
        let marker = data[index];
        index += 1;
        if matches!(marker, 0xD8 | 0xD9 | 0x01) || (0xD0..=0xD7).contains(&marker) {
            continue;
        }
        if index + 2 > data.len() {
            break;
        }
        let length = usize::from(u16::from_be_bytes([data[index], data[index + 1]]));
        if length < 2 || index + length > data.len() {
            break;
        }
        if matches!(marker, 0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF) {
            let height = u32::from(u16::from_be_bytes([data[index + 3], data[index + 4]]));
            let width = u32::from(u16::from_be_bytes([data[index + 5], data[index + 6]]));
            return Some((width, height));
        }
        index += length;
    }
    None
}

fn image_size(path: &Path) -> Option<(u32, u32)> {
    use std::io::Read;
    let mut header = [0_u8; 24];
    let read = std::fs::File::open(path).ok()?.read(&mut header).ok()?;
    if read >= 24 && header.starts_with(b"\x89PNG\r\n\x1a\n") {
        let width = u32::from_be_bytes([header[16], header[17], header[18], header[19]]);
        let height = u32::from_be_bytes([header[20], header[21], header[22], header[23]]);
        return Some((width, height));
    }
    let extension = path.extension()?.to_string_lossy().to_lowercase();
    matches!(extension.as_str(), "jpg" | "jpeg")
        .then(|| jpeg_size(path))
        .flatten()
}

fn is_image(path: &Path) -> bool {
    path.extension()
        .map(|extension| extension.to_string_lossy().to_lowercase())
        .is_some_and(|extension| matches!(extension.as_str(), "jpg" | "jpeg" | "png"))
}

fn files_below(directory: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            files_below(&path, out);
        } else if path.is_file() && is_image(&path) {
            out.push(path);
        }
    }
}

/// The icon of a game (`icon_path`): the theme's `steam_icon_<id>` first, then what Steam cached, a square image before the
/// capsule, header, logo and hero, else the first.
fn icon_path(app_id: &str, roots: &[PathBuf], icon_roots: &[PathBuf]) -> String {
    let prefix = format!("steam_icon_{app_id}.");
    for icon_root in icon_roots {
        let mut candidates = Vec::new();
        if let Ok(sizes) = std::fs::read_dir(icon_root.join("hicolor")) {
            for size in sizes.flatten() {
                if let Ok(files) = std::fs::read_dir(size.path().join("apps")) {
                    candidates.extend(files.flatten().map(|file| file.path()).filter(|path| {
                        path.file_name()
                            .is_some_and(|name| name.to_string_lossy().starts_with(&prefix))
                    }));
                }
            }
        }
        candidates.sort();
        if let Some(found) = candidates.into_iter().find(|path| path.is_file())
            && let Ok(resolved) = found.canonicalize()
        {
            return file_uri(&resolved);
        }
    }
    let mut cached = Vec::new();
    for root in roots {
        files_below(
            &root.join("appcache/librarycache").join(app_id),
            &mut cached,
        );
        if let Ok(users) = std::fs::read_dir(root.join("userdata")) {
            for user in users.flatten() {
                files_below(
                    &user.path().join("config/librarycache").join(app_id),
                    &mut cached,
                );
            }
        }
    }
    cached.sort();
    let resolve = |path: &Path| {
        path.canonicalize()
            .map(|path| file_uri(&path))
            .unwrap_or_default()
    };
    for image in &cached {
        if image_size(image).is_some_and(|(width, height)| width == height) {
            return resolve(image);
        }
    }
    for preferred in [
        "library_capsule.jpg",
        "library_header.jpg",
        "logo.png",
        "library_hero.jpg",
    ] {
        if let Some(image) = cached
            .iter()
            .find(|image| image.file_name().is_some_and(|name| name == preferred))
        {
            return resolve(image);
        }
    }
    cached
        .first()
        .map(|image| resolve(image))
        .unwrap_or_default()
}

/// The installed games, one for each app id (the first library to list it wins) (`installed_games`).
pub fn installed_games(dirs: &Dirs) -> Vec<Game> {
    let roots = dirs.roots();
    let icon_roots = dirs.icon_roots();
    let mut games: Vec<Game> = Vec::new();
    for library in libraries(&roots) {
        let Ok(manifests) = std::fs::read_dir(library.join("steamapps")) else {
            continue;
        };
        let mut manifests: Vec<PathBuf> = manifests
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| {
                path.file_name().is_some_and(|name| {
                    let name = name.to_string_lossy();
                    name.starts_with("appmanifest_") && name.ends_with(".acf")
                })
            })
            .collect();
        manifests.sort();
        for manifest in manifests {
            let Ok(text) = std::fs::read(&manifest) else {
                continue;
            };
            let fields = top_level_fields(&String::from_utf8_lossy(&text));
            let field = |key: &str| {
                fields
                    .iter()
                    .find(|(name, _)| name == key)
                    .map(|(_, value)| value.as_str())
                    .unwrap_or_default()
            };
            let app_id = field("appid");
            let name = field("name").trim();
            if app_id.is_empty()
                || !app_id.bytes().all(|byte| byte.is_ascii_digit())
                || name.is_empty()
                || games.iter().any(|game| game.app_id == app_id)
            {
                continue;
            }
            games.push(Game {
                app_id: app_id.to_owned(),
                name: name.to_owned(),
                icon: icon_path(app_id, &roots, &icon_roots),
            });
        }
    }
    games
}

/// `steam_app_<digits>` of an app id, without `.desktop` (`steamAppIdMatch`).
pub fn app_id_of_window(app_id: &str) -> String {
    let bare = app_id.strip_suffix(".desktop").unwrap_or(app_id);
    steam_app_digits(bare).unwrap_or_default().to_owned()
}

fn steam_app_digits(id: &str) -> Option<&str> {
    let lower = id.to_ascii_lowercase();
    let digits = lower.strip_prefix("steam_app_")?;
    (!digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit()))
        .then(|| &id["steam_app_".len()..])
}

/// The Steam app id of a desktop entry (`steamAppId`): its id `steam_app_<digits>`, else the `steam://rungameid/<digits>` of its
/// `Exec`. Empty when it is no Steam shortcut.
pub fn app_id_of_entry(id: &str, exec: &str) -> String {
    let bare = id.strip_suffix(".desktop").unwrap_or(id);
    if let Some(digits) = steam_app_digits(bare) {
        return digits.to_owned();
    }
    let lower = exec.to_ascii_lowercase();
    let Some(at) = lower.find("steam://rungameid/") else {
        return String::new();
    };
    exec[at + "steam://rungameid/".len()..]
        .chars()
        .take_while(char::is_ascii_digit)
        .collect()
}

/// A title as the QML compares them: trimmed, white space collapsed, lower case (`normalizedTitle`).
pub fn normalised_title(title: &str) -> String {
    title
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// The one value that matches, `None` for none or several (`uniqueMatch`).
pub fn unique<T>(values: impl IntoIterator<Item = T>, test: impl Fn(&T) -> bool) -> Option<T> {
    let mut found = None;
    for value in values {
        if test(&value) {
            if found.is_some() {
                return None;
            }
            found = Some(value);
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().expect("a parent")).expect("a directory");
        std::fs::write(path, text).expect("a file");
    }

    fn manifest(app_id: &str, name: &str) -> String {
        format!(
            "\"AppState\"\n{{\n\t\"appid\"\t\t\"{app_id}\"\n\t\"name\"\t\t\"{name}\"\n\t\"UserConfig\"\n\t{{\n\t\t\"name\"\t\"inner\"\n\t}}\n}}\n"
        )
    }

    /// A made-up Steam install: a root with one game, a second library the root's `libraryfolders.vdf` names with two more, and the
    /// icons Steam cached for some of them.
    fn fixture() -> (tempfile::TempDir, Dirs) {
        let temp = tempfile::tempdir().expect("a directory");
        let home = temp.path().join("home");
        let root = home.join(".local/share/Steam");
        let second = temp.path().join("games library");
        write(
            &root.join("steamapps/appmanifest_1000001.acf"),
            &manifest("1000001", "Example Game One"),
        );
        write(
            &root.join("steamapps/libraryfolders.vdf"),
            &format!(
                "\"libraryfolders\"\n{{\n\t\"0\"\n\t{{\n\t\t\"path\"\t\t\"{}\"\n\t}}\n\t\"1\"\n\t{{\n\t\t\"Path\"\t\t\"{}\"\n\t}}\n}}\n",
                root.display(),
                second.display()
            ),
        );
        write(
            &second.join("steamapps/appmanifest_1000002.acf"),
            &manifest("1000002", "  Example Game  Two "),
        );
        write(
            &second.join("steamapps/appmanifest_1000003.acf"),
            &manifest("1000003", "Proton Example"),
        );
        write(
            &second.join("steamapps/appmanifest_notanid.acf"),
            &manifest("abc", "Broken"),
        );
        // Cached images of game one: the square one is chosen over the capsule.
        let cache = root.join("appcache/librarycache/1000001");
        write(&cache.join("library_capsule.jpg"), "not a picture");
        let mut square = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        square.extend_from_slice(&[0, 0, 0, 64, 0, 0, 0, 64]);
        std::fs::write(cache.join("z_square.png"), square).expect("a picture");
        (
            temp,
            Dirs {
                home: home.clone(),
                data_home: home.join(".local/share"),
                from_env: Vec::new(),
            },
        )
    }

    #[test]
    fn the_games_of_every_library_are_read_with_their_cached_icons() {
        let (_temp, dirs) = fixture();
        let games = installed_games(&dirs);
        let names: Vec<(&str, &str)> = games
            .iter()
            .map(|game| (game.app_id.as_str(), game.name.as_str()))
            .collect();
        assert_eq!(
            names,
            [
                ("1000001", "Example Game One"),
                ("1000002", "Example Game  Two"),
                ("1000003", "Proton Example"),
            ],
            "the manifest's own `name`, trimmed (not a nested one), and no game with an app id that is not digits"
        );
        assert!(
            games[0].icon.starts_with("file://") && games[0].icon.ends_with("/z_square.png"),
            "{:?}",
            games[0].icon
        );
        assert_eq!(games[1].icon, "", "Steam cached nothing for it");
    }

    #[test]
    fn a_home_with_no_steam_has_no_games() {
        let temp = tempfile::tempdir().expect("a directory");
        let dirs = Dirs {
            home: temp.path().to_owned(),
            data_home: temp.path().join("data"),
            from_env: vec![String::new()],
        };
        assert!(installed_games(&dirs).is_empty());
    }

    #[test]
    fn an_entry_and_a_window_name_their_game_by_id_or_exec() {
        assert_eq!(app_id_of_entry("steam_app_42.desktop", ""), "42");
        assert_eq!(app_id_of_entry("Steam_App_42", ""), "42");
        assert_eq!(
            app_id_of_entry("game.desktop", "steam steam://rungameid/77 %U"),
            "77"
        );
        assert_eq!(app_id_of_entry("game.desktop", "game --fullscreen"), "");
        assert_eq!(app_id_of_entry("steam_app_x.desktop", ""), "");
        assert_eq!(app_id_of_window("steam_app_42"), "42");
        assert_eq!(app_id_of_window("steam_app_42.desktop"), "42");
        assert_eq!(app_id_of_window("org.example.App"), "");
    }

    #[test]
    fn titles_compare_as_the_qml_compares_them() {
        assert_eq!(
            normalised_title("  Example   Game\tOne "),
            "example game one"
        );
        assert_eq!(unique([1, 2, 3], |n| *n > 1), None, "two match");
        assert_eq!(unique([1, 2, 3], |n| *n > 2), Some(3));
        assert_eq!(unique([1, 2, 3], |n| *n > 3), None);
    }
}
