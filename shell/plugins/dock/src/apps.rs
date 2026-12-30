//! The installed applications the dock knows windows and pins by (`DesktopEntries` of the QML).
//!
//! A window names its application by an app id that is a desktop file's id, its `StartupWMClass`, or neither. The dock finds the
//! entry for an id exactly first (with and without `.desktop`) and then by looser rules: the same text in another case, the entry's startup class, the last part of a reverse-domain id, the entry's
//! name, the program its `Exec` starts.

use std::collections::HashMap;
use std::rc::Rc;

use bingux_ui::platform::apps::{DesktopAction, DesktopEntry};

use crate::steam::{self, Game};

/// `id` without its `.desktop` (`normaliseAppId`).
pub fn bare(id: &str) -> &str {
    id.strip_suffix(".desktop").unwrap_or(id)
}

/// One application, as the dock shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// The desktop file's id, with `.desktop`: what a launch names.
    pub id: String,
    pub name: String,
    pub icon: String,
    pub startup_class: String,
    pub actions: Vec<DesktopAction>,
    /// The program `Exec` starts, for the loose lookup.
    program: String,
    /// The Steam game this entry starts (`steamAppId`), empty when it is no Steam shortcut.
    pub steam_app_id: String,
}

impl Entry {
    pub fn new(entry: &DesktopEntry) -> Self {
        Self {
            id: entry.id.clone(),
            name: entry.name.clone(),
            icon: entry.icon.clone(),
            startup_class: entry.startup_class.clone(),
            actions: entry.actions.clone(),
            program: program_of(entry.exec.as_deref()),
            steam_app_id: steam::app_id_of_entry(
                &entry.id,
                entry.exec.as_deref().unwrap_or_default(),
            ),
        }
    }

    /// The id a group of this application has (`startupClass` or `id`, without `.desktop`).
    pub fn group_id(&self) -> String {
        let id = if self.startup_class.is_empty() {
            &self.id
        } else {
            &self.startup_class
        };
        bare(id).to_owned()
    }

    /// The identity a pin has (the id without `.desktop`).
    pub fn identity(&self) -> &str {
        bare(&self.id)
    }
}

fn program_of(exec: Option<&str>) -> String {
    exec.and_then(|exec| exec.split_whitespace().next())
        .and_then(|program| program.rsplit('/').next())
        .unwrap_or_default()
        .to_lowercase()
}

/// The installed applications, ready to answer.
#[derive(Clone, Default)]
pub struct Apps {
    entries: Rc<Vec<Entry>>,
    by_id: Rc<HashMap<String, usize>>,
    /// The Steam games installed (`SteamApplications.js`): they name the window of a game that has no entry of its own.
    games: Rc<Vec<Game>>,
    /// The names of `entries` and of `games`, normalised once (`steam::normalised_title`), each in the order of its list: a window
    /// whose title decides is compared to every one of them, and the dock looks up every window again on each title change.
    entry_titles: Rc<Vec<String>>,
    game_titles: Rc<Vec<String>>,
}

impl PartialEq for Apps {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.entries, &other.entries) && Rc::ptr_eq(&self.games, &other.games)
    }
}

impl std::fmt::Debug for Apps {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Apps({} entries)", self.entries.len())
    }
}

impl Apps {
    pub fn new(entries: &[DesktopEntry]) -> Self {
        let entries: Vec<Entry> = entries.iter().map(Entry::new).collect();
        let mut by_id = HashMap::new();
        for (index, entry) in entries.iter().enumerate() {
            by_id.entry(entry.id.clone()).or_insert(index);
        }
        let entry_titles = entries
            .iter()
            .map(|entry| steam::normalised_title(&entry.name))
            .collect();
        Self {
            entries: Rc::new(entries),
            by_id: Rc::new(by_id),
            games: Rc::default(),
            entry_titles: Rc::new(entry_titles),
            game_titles: Rc::default(),
        }
    }

    /// These applications with `games` as the installed Steam games.
    #[must_use]
    pub fn with_games(&self, games: Vec<Game>) -> Self {
        let titles = games
            .iter()
            .map(|game| steam::normalised_title(&game.name))
            .collect();
        Self {
            games: Rc::new(games),
            game_titles: Rc::new(titles),
            ..self.clone()
        }
    }

    /// These applications with the games `other` knows: a rescan of the applications does not forget them.
    #[must_use]
    pub fn keeping_games_of(self, other: &Apps) -> Self {
        Self {
            games: Rc::clone(&other.games),
            game_titles: Rc::clone(&other.game_titles),
            ..self
        }
    }

    /// The entry of a window (`desktopEntryForWindow`): the lookup by app id, except that a Steam game is told from its shortcut, or from
    /// the game's own manifest, by app id and then by title. A shortcut whose game has a cached icon takes it; a game with no shortcut
    /// at all is an entry that runs `steam steam://rungameid/<id>`.
    pub fn for_window(&self, app_id: &str, title: &str) -> Option<Entry> {
        let id = bare(app_id);
        let exact = (!id.is_empty()).then(|| self.lookup(id)).flatten();
        if let Some(exact) = exact
            && exact.steam_app_id.is_empty()
        {
            return Some(exact.clone());
        }
        let wanted = {
            let from_window = steam::app_id_of_window(app_id);
            if from_window.is_empty() {
                exact
                    .map(|entry| entry.steam_app_id.clone())
                    .unwrap_or_default()
            } else {
                from_window
            }
        };
        let decided_by_entry = !id.is_empty() && exact.is_some();
        let title = steam::normalised_title(title);
        let shortcuts = || {
            self.entries
                .iter()
                .zip(self.entry_titles.iter())
                .filter(|(entry, _)| !entry.steam_app_id.is_empty())
        };
        let shortcut = if !wanted.is_empty() {
            steam::unique(shortcuts(), |(entry, _)| entry.steam_app_id == wanted)
        } else if decided_by_entry || title.is_empty() {
            None
        } else {
            steam::unique(shortcuts(), |(_, name)| **name == title)
        }
        .map(|(entry, _)| entry);
        let games = || self.games.iter().zip(self.game_titles.iter());
        let game = if !wanted.is_empty() {
            steam::unique(games(), |(game, _)| game.app_id == wanted)
        } else if decided_by_entry || title.is_empty() {
            None
        } else {
            steam::unique(games(), |(_, name)| **name == title)
        }
        .map(|(game, _)| game);
        match (shortcut, game) {
            (Some(shortcut), Some(game)) if !game.icon.is_empty() => Some(Entry {
                icon: game.icon.clone(),
                steam_app_id: game.app_id.clone(),
                ..shortcut.clone()
            }),
            (Some(shortcut), _) => Some(shortcut.clone()),
            (None, Some(game)) => Some(Entry {
                id: format!("steam_app_{}", game.app_id),
                name: game.name.clone(),
                icon: if game.icon.is_empty() {
                    "application-x-executable".to_owned()
                } else {
                    game.icon.clone()
                },
                startup_class: String::new(),
                actions: Vec::new(),
                program: "steam".to_owned(),
                steam_app_id: game.app_id.clone(),
            }),
            (None, None) => exact.cloned(),
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The entry with exactly this id, with or without `.desktop`.
    pub fn by_id(&self, id: &str) -> Option<&Entry> {
        let index = self
            .by_id
            .get(id)
            .or_else(|| self.by_id.get(&format!("{id}.desktop")))?;
        self.entries.get(*index)
    }

    /// The entry an app id most likely means, when it is not a file id.
    pub fn heuristic(&self, id: &str) -> Option<&Entry> {
        let lower = bare(id).to_lowercase();
        if lower.is_empty() {
            return None;
        }
        let find = |test: &dyn Fn(&Entry) -> bool| self.entries.iter().find(|entry| test(entry));
        find(&|entry| bare(&entry.id).to_lowercase() == lower)
            .or_else(|| find(&|entry| bare(&entry.startup_class).to_lowercase() == lower))
            .or_else(|| {
                find(&|entry| {
                    bare(&entry.id)
                        .rsplit('.')
                        .next()
                        .is_some_and(|tail| tail.to_lowercase() == lower)
                })
            })
            .or_else(|| find(&|entry| entry.name.to_lowercase() == lower))
            .or_else(|| find(&|entry| !entry.program.is_empty() && entry.program == lower))
    }

    /// The entry of an app id: exact, else the loose rules.
    pub fn lookup(&self, id: &str) -> Option<&Entry> {
        let id = bare(id);
        if id.is_empty() {
            return None;
        }
        self.by_id(id).or_else(|| self.heuristic(id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bingux_ui::platform::apps::parse_entry;

    fn entry(id: &str, name: &str, exec: &str, extra: &str) -> DesktopEntry {
        parse_entry(
            id,
            &format!("[Desktop Entry]\nType=Application\nName={name}\nExec={exec}\nIcon={id}-icon\n{extra}"),
        )
        .expect("a valid entry")
    }

    fn apps() -> Apps {
        Apps::new(&[
            entry(
                "org.example.Viewer.desktop",
                "Image Viewer",
                "/usr/bin/imgview %f",
                "",
            ),
            entry(
                "editor.desktop",
                "Text Editor",
                "editor",
                "StartupWMClass=EditorWindow\n",
            ),
        ])
    }

    #[test]
    fn an_exact_id_is_found_with_and_without_the_suffix() {
        let apps = apps();
        assert_eq!(apps.lookup("editor").unwrap().id, "editor.desktop");
        assert_eq!(apps.lookup("editor.desktop").unwrap().id, "editor.desktop");
    }

    #[test]
    fn the_loose_rules_find_a_class_a_tail_a_name_or_a_program() {
        let apps = apps();
        assert_eq!(apps.lookup("EDITOR").unwrap().id, "editor.desktop");
        assert_eq!(apps.lookup("editorwindow").unwrap().id, "editor.desktop");
        assert_eq!(
            apps.lookup("viewer").unwrap().id,
            "org.example.Viewer.desktop"
        );
        assert_eq!(
            apps.lookup("Image Viewer").unwrap().id,
            "org.example.Viewer.desktop"
        );
        assert_eq!(
            apps.lookup("imgview").unwrap().id,
            "org.example.Viewer.desktop"
        );
        assert!(apps.lookup("unknown").is_none());
        assert!(apps.lookup("").is_none());
    }

    #[test]
    fn a_group_is_the_startup_class_or_the_id() {
        let apps = apps();
        assert_eq!(apps.lookup("editor").unwrap().group_id(), "EditorWindow");
        assert_eq!(
            apps.lookup("viewer").unwrap().group_id(),
            "org.example.Viewer"
        );
        assert_eq!(
            apps.lookup("viewer").unwrap().identity(),
            "org.example.Viewer"
        );
    }

    fn game(app_id: &str, name: &str, icon: &str) -> Game {
        Game {
            app_id: app_id.to_owned(),
            name: name.to_owned(),
            icon: icon.to_owned(),
        }
    }

    /// An installed shortcut for game 1000001 with no icon of its own, a plain editor, and games 1000001 and 1000002 (the second has
    /// no shortcut).
    fn steam_apps() -> Apps {
        Apps::new(&[
            entry(
                "steam_app_1000001.desktop",
                "Example Game One",
                "steam steam://rungameid/1000001",
                "",
            ),
            entry("editor.desktop", "Editor", "editor %F", ""),
        ])
        .with_games(vec![
            game("1000001", "Example Game One", "file:///cache/one.png"),
            game("1000002", "Example Game Two", ""),
        ])
    }

    #[test]
    fn a_window_of_an_ordinary_application_is_looked_up_as_before() {
        let apps = steam_apps();
        assert_eq!(
            apps.for_window("editor", "Anything").unwrap().id,
            "editor.desktop"
        );
        assert!(apps.for_window("nothing-like-it", "Anything").is_none());
    }

    #[test]
    fn a_shortcut_with_a_game_takes_the_games_cached_icon() {
        let entry = steam_apps()
            .for_window("steam_app_1000001", "Whatever it says")
            .unwrap();
        assert_eq!(entry.id, "steam_app_1000001.desktop");
        assert_eq!(entry.icon, "file:///cache/one.png");
        assert_eq!(entry.steam_app_id, "1000001");
    }

    #[test]
    fn a_game_with_no_shortcut_is_an_entry_that_runs_steam() {
        let entry = steam_apps()
            .for_window("steam_app_1000002", "Example Game Two")
            .unwrap();
        assert_eq!(
            entry.id, "steam_app_1000002",
            "the launcher starts it by this id"
        );
        assert_eq!(entry.name, "Example Game Two");
        assert_eq!(
            entry.icon, "application-x-executable",
            "Steam cached no icon"
        );
        assert_eq!(entry.group_id(), "steam_app_1000002");
        assert_eq!(entry.steam_app_id, "1000002");
    }

    #[test]
    fn a_window_with_another_app_id_is_found_by_its_title_when_the_title_is_unique() {
        let apps = steam_apps();
        // An app id that names an entry decides: the title is not asked (an editor's window titled like a game is the editor).
        assert_eq!(
            apps.for_window("editor", "Example Game Two").unwrap().id,
            "editor.desktop"
        );
        // An app id that names no entry (an engine's own) leaves the title to name the game.
        let engine = apps.for_window("some-engine", "Example Game Two").unwrap();
        assert_eq!(engine.steam_app_id, "1000002");
        // No app id at all: the title names the game (case and spacing do not matter).
        let found = apps.for_window("", "  example   GAME two ").unwrap();
        assert_eq!(found.steam_app_id, "1000002");
        assert!(apps.for_window("", "No such game").is_none());
    }

    #[test]
    fn a_second_game_of_the_same_title_makes_the_title_say_nothing() {
        let apps = steam_apps().with_games(vec![
            game("1000002", "Twin", ""),
            game("1000003", "Twin", ""),
        ]);
        assert!(apps.for_window("", "Twin").is_none());
    }

    #[test]
    fn a_rescan_of_the_applications_keeps_the_games() {
        let apps = steam_apps();
        let rescanned = Apps::new(&[entry("editor.desktop", "Editor", "editor %F", "")])
            .keeping_games_of(&apps);
        assert!(rescanned.for_window("steam_app_1000002", "").is_some());
        // The normalised titles of the games went with them: the title still names the game.
        assert_eq!(
            rescanned
                .for_window("", " Example  GAME two")
                .map(|entry| entry.steam_app_id),
            Some("1000002".to_owned())
        );
    }
}
