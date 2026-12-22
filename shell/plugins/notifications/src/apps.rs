//! The desktop entries a notification can name, and which of them a click on a card should raise or start
//! (`NotificationState.applicationFor` and `activationTarget`).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// How long the entries read from the disk are trusted before a lookup that missed reads them again.
const REREAD: Duration = Duration::from_secs(1);
/// How long they are trusted at all.
const STALE: Duration = Duration::from_secs(30);

/// One desktop entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct App {
    /// The entry's id: its file name without `.desktop`, with the directories of a nested entry joined by `-`.
    pub id: String,
    /// `Name`.
    pub name: String,
    /// `StartupWMClass`: the window class the application's windows carry, when it differs from the id.
    pub startup_class: String,
    /// The file.
    pub path: PathBuf,
}

/// What a click on a card with no default action of its own does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Identity {
    /// The names a window of the application may carry as its `app_id`, lower-case and without `.desktop`.
    pub window_ids: Vec<String>,
    /// The entry that starts it, if one is known.
    pub app: Option<App>,
}

/// The lower-case form of a window class or an entry id, without a `.desktop` ending.
pub fn plain(text: &str) -> String {
    text.strip_suffix(".desktop").unwrap_or(text).to_lowercase()
}

/// The desktop entries of the session, read from the data directories and read again when they may have changed.
#[derive(Default)]
pub struct Catalogue {
    apps: Vec<App>,
    read_at: Option<Instant>,
}

impl Catalogue {
    /// Who a notification is from: the names its windows carry, and the entry that starts it.
    pub fn identify(&mut self, desktop_entry: &str, app_name: &str) -> Identity {
        let mut found = self.lookup(desktop_entry, app_name);
        let missed = found.is_none() && self.read_at.is_none_or(|at| at.elapsed() > REREAD);
        if missed || self.read_at.is_none_or(|at| at.elapsed() > STALE) {
            self.read();
            found = self.lookup(desktop_entry, app_name);
        }
        let mut window_ids: Vec<String> = Vec::new();
        for id in [
            plain(desktop_entry),
            found.as_ref().map(|a| plain(&a.id)).unwrap_or_default(),
            found
                .as_ref()
                .map(|a| plain(&a.startup_class))
                .unwrap_or_default(),
        ] {
            if !id.is_empty() && !window_ids.contains(&id) {
                window_ids.push(id);
            }
        }
        Identity {
            window_ids,
            app: found,
        }
    }

    /// `applicationFor`: the entry named by `desktop_entry`, or the one whose id, window class or name is the identity of
    /// the notification, when that is only one entry.
    fn lookup(&self, desktop_entry: &str, app_name: &str) -> Option<App> {
        let named = if desktop_entry.is_empty() {
            app_name
        } else {
            desktop_entry
        };
        let identity = plain(named);
        if identity.is_empty() {
            return None;
        }
        if !desktop_entry.is_empty() {
            let wanted = plain(desktop_entry);
            if let Some(app) = self.apps.iter().find(|a| plain(&a.id) == wanted) {
                return Some(app.clone());
            }
        }
        let mut aliases: HashMap<String, Option<&App>> = HashMap::new();
        for app in &self.apps {
            let keys: HashSet<String> =
                [plain(&app.id), plain(&app.startup_class), plain(&app.name)]
                    .into_iter()
                    .filter(|k| !k.is_empty())
                    .collect();
            for key in keys {
                aliases
                    .entry(key)
                    .and_modify(|held| {
                        if held.is_some_and(|h| h != app) {
                            *held = None;
                        }
                    })
                    .or_insert(Some(app));
            }
        }
        aliases.get(&identity).copied().flatten().cloned()
    }

    fn read(&mut self) {
        self.apps = read_all(&data_dirs());
        self.read_at = Some(Instant::now());
    }
}

/// The directories entries are in, the user's first.
fn data_dirs() -> Vec<PathBuf> {
    let home = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")));
    let system = std::env::var("XDG_DATA_DIRS")
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".to_owned());
    home.into_iter()
        .chain(system.split(':').map(PathBuf::from))
        .filter(|p| p.is_absolute())
        .map(|p| p.join("applications"))
        .collect()
}

fn read_all(dirs: &[PathBuf]) -> Vec<App> {
    let mut seen = HashSet::new();
    let mut apps = Vec::new();
    for dir in dirs {
        collect(dir, dir, &mut seen, &mut apps);
    }
    apps
}

fn collect(root: &Path, dir: &Path, seen: &mut HashSet<String>, apps: &mut Vec<App>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|e| e.path())).collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            collect(root, &path, seen, apps);
        } else if path.extension().is_some_and(|e| e == "desktop")
            && let Some(app) = parse(root, &path)
            && seen.insert(app.id.clone())
        {
            apps.push(app);
        }
    }
}

fn parse(root: &Path, path: &Path) -> Option<App> {
    let relative = path.strip_prefix(root).ok()?.with_extension("");
    let id = relative
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("-");
    let text = std::fs::read_to_string(path).ok()?;
    let mut app = App {
        id,
        name: String::new(),
        startup_class: String::new(),
        path: path.to_path_buf(),
    };
    let (mut kind, mut hidden) = (String::new(), false);
    let mut inside = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            inside = line == "[Desktop Entry]";
        } else if inside && let Some((key, value)) = line.split_once('=') {
            let value = value.trim();
            match key.trim() {
                "Name" => app.name = value.to_owned(),
                "StartupWMClass" => app.startup_class = value.to_owned(),
                "Hidden" => hidden = value == "true",
                "Type" => kind = value.to_owned(),
                _ => {}
            }
        }
    }
    (kind == "Application" && !hidden).then_some(app)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(dir: &Path, name: &str, body: &str) {
        let path = dir.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, body).unwrap();
    }

    fn catalogue(files: &[(&str, &str)]) -> Catalogue {
        let dir = tempfile::tempdir().unwrap();
        for (name, body) in files {
            write(dir.path(), name, body);
        }
        let apps = read_all(&[dir.path().to_path_buf()]);
        Catalogue {
            apps,
            read_at: Some(Instant::now()),
        }
    }

    const FILES: &str =
        "[Desktop Entry]\nType=Application\nName=Files\nStartupWMClass=files-window\nExec=files\n";
    const MAIL: &str = "[Desktop Entry]\nType=Application\nName=Mail\nExec=mail\n";

    #[test]
    fn an_entry_is_found_by_its_id_its_window_class_or_its_name() {
        let mut apps = catalogue(&[("org.example.Files.desktop", FILES), ("mail.desktop", MAIL)]);
        let by_id = apps.identify("org.example.Files.desktop", "Files");
        assert_eq!(
            by_id.app.as_ref().map(|a| a.id.as_str()),
            Some("org.example.Files")
        );
        let by_name = apps.identify("", "Mail");
        assert_eq!(by_name.app.as_ref().map(|a| a.id.as_str()), Some("mail"));
        let by_class = apps.identify("files-window", "x");
        assert_eq!(
            by_class.app.as_ref().map(|a| a.name.as_str()),
            Some("Files")
        );
        assert!(
            by_class
                .window_ids
                .contains(&"org.example.files".to_owned())
        );
        assert!(by_class.window_ids.contains(&"files-window".to_owned()));
    }

    #[test]
    fn two_entries_with_one_name_are_not_a_match_and_hidden_ones_are_skipped() {
        let mut apps = catalogue(&[
            ("a.desktop", MAIL),
            ("b.desktop", MAIL),
            (
                "c.desktop",
                "[Desktop Entry]\nType=Application\nName=Gone\nHidden=true\n",
            ),
        ]);
        apps.read_at = Some(Instant::now());
        assert!(apps.identify("", "Mail").app.is_none());
        assert!(apps.identify("", "Gone").app.is_none());
    }

    #[test]
    fn nested_entries_are_named_with_dashes() {
        let apps = catalogue(&[("nested/viewer.desktop", MAIL)]);
        assert_eq!(apps.apps[0].id, "nested-viewer");
    }
}
