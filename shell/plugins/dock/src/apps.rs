//! The installed applications the dock knows windows and pins by (`DesktopEntries` of the QML).
//!
//! A window names its application by an app id that is a desktop file's id, its `StartupWMClass`, or neither. The dock finds the
//! entry for an id exactly first (with and without `.desktop`) and then by looser rules: the same text in another case, the entry's startup class, the last part of a reverse-domain id, the entry's
//! name, the program its `Exec` starts.

use std::collections::HashMap;
use std::rc::Rc;

use bingux_ui::platform::apps::{DesktopAction, DesktopEntry};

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
}

impl PartialEq for Apps {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.entries, &other.entries)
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
        Self {
            entries: Rc::new(entries),
            by_id: Rc::new(by_id),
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
}
