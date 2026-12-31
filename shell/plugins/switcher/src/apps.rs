//! The application a window belongs to: its name and icon, from its desktop entry.
//!
//! `WindowSwitcher.qml:227-240` finds the entry with `DesktopEntries.byId(id)`, then `heuristicLookup(id)`, and takes its name and
//! its icon (`application-x-executable` when it has none). The lookup reads files, so it runs on a thread of its own, which also
//! finds the icon's file for the cards ([`SwitcherCard::warm_icon`]), and the answer is posted back to the plugin's thread. The
//! plugin asks as windows come and change ([`Switcher::prefetch`](crate::switcher::Switcher::prefetch)), so a strip finds its
//! windows' applications known; a window asked for a moment ago has the generic icon and its title until the answer arrives.

use bingux_shell_host::{Say, Worker};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{Receiver, Sender, channel};

use gnoblin::{Host, LogLevel};

use bingux_ui::desktop::SwitcherCard;
use bingux_ui::platform::apps::{DesktopEntry, Dirs, find_entry, scan};

/// The icon of a window whose application has none (`WindowSwitcher.qml:239`).
pub const GENERIC_ICON: &str = "application-x-executable";

/// What the switcher shows of a window's application.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppInfo {
    /// The entry's file id, empty when no entry was found.
    pub id: String,
    /// The entry's name, empty when no entry was found.
    pub name: String,
    /// An icon name or an absolute path.
    pub icon: String,
    /// The entry's `StartupWMClass`, empty when it has none.
    pub startup_class: String,
}

impl AppInfo {
    fn of(entry: Option<DesktopEntry>) -> Self {
        match entry {
            Some(entry) => Self {
                startup_class: entry
                    .path
                    .as_deref()
                    .map(crate::badges::startup_class)
                    .unwrap_or_default(),
                icon: if entry.icon.is_empty() {
                    GENERIC_ICON.to_owned()
                } else {
                    entry.icon
                },
                id: entry.id,
                name: entry.name,
            },
            None => Self {
                id: String::new(),
                name: String::new(),
                icon: GENERIC_ICON.to_owned(),
                startup_class: String::new(),
            },
        }
    }
}

/// The entry for an application id: by id, then by what Quickshell's `heuristicLookup` tries: the id in lower case, the last
/// part of a reverse-domain id, an entry whose `StartupWMClass` is the id apart from its case (a window's app id is its class, and
/// an entry names the class its windows carry), and an entry whose own id or name is the id apart from its case.
pub fn lookup(dirs: &Dirs, app_id: &str) -> Option<DesktopEntry> {
    let id = app_id.strip_suffix(".desktop").unwrap_or(app_id);
    if id.is_empty() {
        return None;
    }
    let lower = id.to_lowercase();
    let last = lower.rsplit('.').next().unwrap_or(&lower).to_owned();
    for candidate in [id.to_owned(), lower.clone(), last.clone()] {
        if let Some(entry) = find_entry(dirs, &format!("{candidate}.desktop")) {
            return Some(entry);
        }
    }
    let entries = scan(dirs);
    if let Some(entry) = entries.iter().find(|entry| {
        !entry.startup_class.is_empty() && entry.startup_class.to_lowercase() == lower
    }) {
        return Some(entry.clone());
    }
    entries.into_iter().find(|entry| {
        let stem = entry
            .id
            .strip_suffix(".desktop")
            .unwrap_or(&entry.id)
            .to_lowercase();
        stem == lower || stem == last || entry.name.to_lowercase() == lower
    })
}

/// The lookups, their answers, and the thread that makes them.
///
/// Dropping it closes the request channel and then joins the thread (the field order is the order they are dropped in).
pub struct Apps {
    known: RefCell<HashMap<String, AppInfo>>,
    asked: RefCell<HashSet<String>>,
    to_worker: Sender<String>,
    _worker: Option<Worker>,
}

impl Apps {
    /// Starts the lookup thread. `answer` is called on the plugin's thread through `post` with each result.
    pub fn start(
        host: &Host,
        post: impl Fn(Box<dyn FnOnce() + Send>) + Send + 'static,
        answer: fn(String, AppInfo),
    ) -> Self {
        let (to_worker, requests) = channel();
        let worker = spawn(host, requests, post, answer);
        Self {
            known: RefCell::new(HashMap::new()),
            asked: RefCell::new(HashSet::new()),
            to_worker,
            _worker: worker,
        }
    }

    /// What is known of the application `app_id`; asks for it when it is not.
    pub fn get(&self, app_id: &str) -> Option<AppInfo> {
        if let Some(info) = self.known.borrow().get(app_id) {
            return Some(info.clone());
        }
        if self.asked.borrow_mut().insert(app_id.to_owned()) {
            let _ = self.to_worker.send(app_id.to_owned());
        }
        None
    }

    /// Takes an answer in. True when it is new. The colour of the icon (the sound badge's) starts to be read on a worker now, as the
    /// dock does when it knows a tile's icon, so it is there when the strip is drawn: a draw that waits for it has the desktop's
    /// accent, and nothing draws again when it arrives.
    pub fn learn(&self, app_id: String, info: AppInfo) -> bool {
        bingux_ui::desktop::prefetch_icon_accent(&info.icon);
        self.known.borrow_mut().insert(app_id, info.clone()) != Some(info)
    }
}

fn spawn(
    host: &Host,
    requests: Receiver<String>,
    post: impl Fn(Box<dyn FnOnce() + Send>) + Send + 'static,
    answer: fn(String, AppInfo),
) -> Option<Worker> {
    let spawned = Worker::spawn(
        "switcher-apps",
        || {},
        move |_| {
            let dirs = Dirs::from_env();
            // The icon of a window with no entry, and of one not looked up yet, is the first a card may draw.
            SwitcherCard::warm_icon(GENERIC_ICON);
            while let Ok(app_id) = requests.recv() {
                let info = AppInfo::of(lookup(&dirs, &app_id));
                SwitcherCard::warm_icon(&info.icon);
                post(Box::new(move || answer(app_id, info)));
            }
        },
    );
    match spawned {
        Ok(worker) => Some(worker),
        Err(error) => {
            host.say(
                LogLevel::Warn,
                &format!("switcher: the application lookup could not start: {error}"),
            );
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    fn dirs(root: &Path) -> Dirs {
        Dirs {
            data_home: root.join("home"),
            data_dirs: vec![root.join("share")],
            ..Dirs::default()
        }
    }

    fn entry(root: &Path, file: &str, name: &str, icon: &str) -> PathBuf {
        let dir = root.join("share").join("applications");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(file);
        let icon_line = if icon.is_empty() {
            String::new()
        } else {
            format!("Icon={icon}\n")
        };
        std::fs::write(
            &path,
            format!("[Desktop Entry]\nType=Application\nName={name}\nExec=true\n{icon_line}"),
        )
        .unwrap();
        path
    }

    /// `AppIcon.qml:124-125`: the sound badge takes the icon's colour. The icon's palette is read when the application is learned,
    /// with no strip drawn: nothing draws again when a palette arrives, so the draw that comes has it already.
    #[test]
    fn an_application_that_is_learned_has_its_icons_colour_read_before_any_draw() {
        let root = scratch("accent");
        let icon = root.join("red.svg");
        std::fs::write(
            &icon,
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32"><rect width="32" height="32" fill="#e03030"/></svg>"##,
        )
        .unwrap();
        let apps = Apps {
            known: RefCell::new(HashMap::new()),
            asked: RefCell::new(HashSet::new()),
            to_worker: channel().0,
            _worker: None,
        };
        let name = icon.display().to_string();
        let info = AppInfo {
            id: "org.example.Red.desktop".to_owned(),
            name: "Red".to_owned(),
            icon: name.clone(),
            startup_class: String::new(),
        };
        assert!(!bingux_ui::desktop::icon_accent_read(&name));
        assert!(apps.learn("org.example.Red".to_owned(), info));
        let began = std::time::Instant::now();
        while !bingux_ui::desktop::icon_accent_read(&name)
            && began.elapsed() < std::time::Duration::from_secs(20)
        {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(
            bingux_ui::desktop::icon_accent_read(&name),
            "the palette was read with nothing drawn"
        );
    }

    fn scratch(name: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("bingux-switcher-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn an_entry_is_found_by_its_id_with_or_without_desktop() {
        let root = scratch("id");
        entry(&root, "org.example.Notes.desktop", "Notes", "notes-icon");
        let found = lookup(&dirs(&root), "org.example.Notes").unwrap();
        assert_eq!(found.name, "Notes");
        assert!(lookup(&dirs(&root), "org.example.Notes.desktop").is_some());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn an_id_in_another_case_is_found() {
        let root = scratch("case");
        entry(&root, "firefox.desktop", "Firefox", "firefox");
        assert_eq!(lookup(&dirs(&root), "Firefox").unwrap().name, "Firefox");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_last_part_of_a_reverse_domain_id_is_tried() {
        let root = scratch("last");
        entry(&root, "gedit.desktop", "Text Editor", "gedit");
        assert_eq!(
            lookup(&dirs(&root), "org.gnome.gedit").unwrap().name,
            "Text Editor"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn an_application_with_no_entry_has_the_generic_icon() {
        let root = scratch("none");
        let info = AppInfo::of(lookup(&dirs(&root), "unknown-app"));
        assert_eq!(info.icon, GENERIC_ICON);
        assert!(info.name.is_empty());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn an_entry_with_no_icon_has_the_generic_icon() {
        let root = scratch("noicon");
        entry(&root, "plain.desktop", "Plain", "");
        assert_eq!(
            AppInfo::of(lookup(&dirs(&root), "plain")).icon,
            GENERIC_ICON
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// `heuristicLookup`: a window's app id is its class, and an entry names the class its windows carry in `StartupWMClass`, so an
    /// app id that is no entry's id or name is found by it, apart from its case; the entry's name and icon are then the window's.
    #[test]
    fn an_entry_is_found_by_its_startup_class() {
        let root = scratch("class");
        let dir = root.join("share").join("applications");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("org.example.Viewer.desktop"),
            "[Desktop Entry]\nType=Application\nName=Image Viewer\nExec=true\nIcon=viewer-icon\nStartupWMClass=ViewerWindow\n",
        )
        .unwrap();
        let found = lookup(&dirs(&root), "viewerwindow").unwrap();
        assert_eq!(found.name, "Image Viewer");
        let info = AppInfo::of(Some(found));
        assert_eq!(info.icon, "viewer-icon");
        assert_eq!(info.startup_class, "ViewerWindow");
        assert!(lookup(&dirs(&root), "other-window").is_none());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
