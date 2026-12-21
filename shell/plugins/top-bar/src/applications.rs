//! Which installed application a process belongs to (`ProcessApplications.js`): the process table shows the application's own
//! icon and name when the process is one.
//!
//! A process is looked up by its executable's name and then by its own name. A desktop entry is found by its id (with or without
//! `.desktop`), then by an alias: the id, the application's name, its startup class and the program its `Exec` starts, all
//! lower case. An alias two entries share names neither of them. A name no entry has by those rules is tried against the last
//! part of each reverse-domain id (`org.example.Viewer` is `viewer`).

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::mpsc::Receiver;

use bingux_shell_host::LateWaker;
use bingux_ui::platform::apps::{self, DesktopEntry, Dirs};

use crate::wire;

/// What a process shows of its application.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub name: String,
    pub icon: String,
}

#[derive(Default)]
struct Index {
    by_id: HashMap<String, Found>,
    /// `None` for an alias two entries share.
    aliases: HashMap<String, Option<Found>>,
    /// The last part of a reverse-domain id, with the entries that end so.
    by_tail: HashMap<String, Vec<Found>>,
}

/// The installed applications, ready to answer which one a process is.
#[derive(Clone, Default)]
pub struct Applications {
    index: Rc<Index>,
}

impl PartialEq for Applications {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.index, &other.index)
    }
}

/// Reads the desktop entries on this machine. It reads files: call it off the plugin's thread.
pub fn scan() -> Vec<DesktopEntry> {
    apps::scan(&Dirs::from_env())
}

/// Starts reading the desktop entries on a worker thread; the receiver gets them once, and the plugin's loop is woken.
pub fn start(wake: &LateWaker) -> Receiver<Vec<DesktopEntry>> {
    let (outbox, entries) = wire::channel(wake);
    let _ = std::thread::Builder::new()
        .name("top-bar-applications".to_owned())
        .spawn(move || {
            let _ = outbox.send(scan());
        });
    entries
}

fn bare(id: &str) -> &str {
    id.strip_suffix(".desktop").unwrap_or(id)
}

fn program_of(exec: Option<&str>) -> String {
    exec.and_then(|exec| exec.split_whitespace().next())
        .and_then(|program| program.rsplit('/').next())
        .unwrap_or_default()
        .to_owned()
}

impl Applications {
    /// The index of `entries`.
    pub fn new(entries: &[DesktopEntry]) -> Self {
        let mut index = Index::default();
        for entry in entries {
            let found = Found {
                name: entry.name.clone(),
                icon: entry.icon.clone(),
            };
            index.by_id.insert(entry.id.clone(), found.clone());
            index
                .by_tail
                .entry(
                    bare(&entry.id)
                        .rsplit('.')
                        .next()
                        .unwrap_or_default()
                        .to_lowercase(),
                )
                .or_default()
                .push(found.clone());
            let mut keys = vec![
                bare(&entry.id).to_lowercase(),
                entry.name.to_lowercase(),
                bare(&entry.startup_class).to_lowercase(),
                bare(&program_of(entry.exec.as_deref())).to_lowercase(),
            ];
            keys.retain(|key| !key.is_empty());
            keys.sort();
            keys.dedup();
            for key in keys {
                let shared = index.aliases.contains_key(&key);
                index
                    .aliases
                    .insert(key, if shared { None } else { Some(found.clone()) });
            }
        }
        Self {
            index: Rc::new(index),
        }
    }

    /// The application the process with this `executable` and `name` belongs to, if one does.
    pub fn lookup(&self, name: &str, executable: &str) -> Option<&Found> {
        let names: Vec<&str> = [executable, name]
            .into_iter()
            .filter(|name| !name.is_empty())
            .collect();
        for name in &names {
            let exact = self
                .index
                .by_id
                .get(*name)
                .or_else(|| self.index.by_id.get(&format!("{name}.desktop")));
            if let Some(found) = exact {
                return Some(found);
            }
            if let Some(Some(found)) = self.index.aliases.get(&name.to_lowercase()) {
                return Some(found);
            }
        }
        let first = names.first()?.to_lowercase();
        // An alias two entries share names neither of them, here as above.
        if self.index.aliases.contains_key(&first) {
            return None;
        }
        match self.index.by_tail.get(&first).map(Vec::as_slice) {
            Some([only]) => Some(only),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str, name: &str, exec: &str, icon: &str) -> DesktopEntry {
        apps::parse_entry(
            id,
            &format!("[Desktop Entry]\nType=Application\nName={name}\nExec={exec}\nIcon={icon}\n"),
        )
        .expect("a valid entry")
    }

    fn sample() -> Applications {
        Applications::new(&[
            entry(
                "org.example.Viewer.desktop",
                "Image Viewer",
                "/usr/bin/imgview %f",
                "viewer-icon",
            ),
            entry("editor.desktop", "Editor", "editor", "editor-icon"),
            entry(
                "editor-two.desktop",
                "Editor",
                "editor-two",
                "editor-two-icon",
            ),
        ])
    }

    #[test]
    fn a_process_is_found_by_the_id_the_program_or_the_name_of_an_entry() {
        let apps = sample();
        assert_eq!(
            apps.lookup("x", "editor.desktop").unwrap().icon,
            "editor-icon"
        );
        assert_eq!(apps.lookup("", "imgview").unwrap().name, "Image Viewer");
        assert_eq!(apps.lookup("Image Viewer", "").unwrap().icon, "viewer-icon");
    }

    #[test]
    fn a_name_two_entries_share_names_neither() {
        assert_eq!(sample().lookup("Editor", ""), None);
    }

    #[test]
    fn the_last_part_of_a_reverse_domain_id_finds_its_entry() {
        let found = sample().lookup("Viewer", "").unwrap().clone();
        assert_eq!(found.icon, "viewer-icon");
    }

    #[test]
    fn an_unknown_process_has_no_application() {
        assert_eq!(sample().lookup("kworker", "kworker"), None);
    }
}
