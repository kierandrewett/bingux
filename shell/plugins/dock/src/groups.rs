//! The dock's tiles: one group per application, from the pins, the folders and the windows (`refreshAppGroupsNow`,
//! `Dock.qml:1300-1514`).
//!
//! A group is an application: the pinned ones first, then the running ones that are not pinned. Folder members are hidden in their
//! folder, and a folder's windows are the union of its members'. A group that has gone keeps its slot, marked `exiting`, until its
//! motion out is over.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::{Duration, Instant};

use crate::apps::{Apps, Entry, bare};
use crate::folders::{self, Folder};
use crate::windows::{Window, WindowId};

/// How long a departing slot may take before it is removed whether its motion ended or not: three motions and 400 ms
/// (`exitSweep`).
pub const EXIT_LIMIT: Duration = Duration::from_millis(120 * 3 + 400);

/// Where a tile is in its life.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Presence {
    /// It has been there.
    #[default]
    Settled,
    /// It appeared after the dock was shown, and comes in.
    Entering,
    /// Its application is gone; it keeps its slot until its motion out is over.
    Exiting,
}

/// One tile of the dock.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Group {
    pub id: String,
    pub entry: Option<Entry>,
    /// What an application with no desktop entry is called: its app id, else its window's title, else "Window".
    pub display_name: String,
    pub windows: Vec<WindowId>,
    pub presence: Presence,
    pub folder: bool,
}

impl Group {
    pub fn entering(&self) -> bool {
        self.presence == Presence::Entering
    }

    pub fn exiting(&self) -> bool {
        self.presence == Presence::Exiting
    }

    /// The identity a pin of this group has: its entry's id without `.desktop`, else its own id.
    pub fn identity(&self) -> String {
        bare(self.entry.as_ref().map_or(&self.id, |entry| &entry.id)).to_owned()
    }
}

/// What the dock is saved as and what runs now.
#[derive(Clone, Copy)]
pub struct Inputs<'a> {
    /// The pinned applications' identities.
    pub pinned: &'a [String],
    /// The saved order.
    pub order: &'a [String],
    pub folders: &'a [Folder],
    /// Every window the compositor has, in its order.
    pub windows: &'a [Window],
    pub apps: &'a Apps,
    /// Whether the dock has been shown: until then nothing enters, and the saved order is not disturbed.
    pub startup_ready: bool,
    /// A window with no app id that appeared while a launch was pending belongs to that launch's group.
    pub associations: &'a BTreeMap<WindowId, String>,
}

/// The state the grouping carries from one pass to the next.
#[derive(Clone, Debug, Default)]
pub struct Grouper {
    /// The groups last made, exiting ones included.
    pub groups: Vec<Group>,
    /// The groups of the folders' members, by member identity, for the card and the folder's tile.
    pub member_groups: HashMap<String, Group>,
    observed_order: Vec<String>,
    /// The running groups, in the order their newest windows opened.
    open_order: Vec<String>,
    newest: HashMap<String, u64>,
    serials: HashMap<WindowId, u64>,
    next_serial: u64,
    exit_started: HashMap<String, Instant>,
}

/// The groups being made in a pass, and the way a window or a pin finds its own.
struct Made<'a> {
    groups: &'a mut Vec<Group>,
    index_of: &'a mut HashMap<String, usize>,
    discovery: &'a mut HashMap<String, usize>,
    apps: &'a Apps,
}

impl Made<'_> {
    /// The group of an app id: made if there is none. A group is its entry's startup class or id, else the app id, else
    /// `fallback`; `None` when there is nothing to call it by.
    fn add(&mut self, app_id: &str, fallback: &str, title: &str) -> Option<usize> {
        let normalised = bare(app_id).to_owned();
        if normalised.is_empty() && fallback.is_empty() {
            return None;
        }
        let entry = self.apps.lookup(&normalised).cloned();
        let identity = entry.as_ref().map(Entry::group_id).unwrap_or_default();
        let id = if !identity.is_empty() {
            identity
        } else if !normalised.is_empty() {
            normalised.clone()
        } else {
            fallback.to_owned()
        };
        if let Some(index) = self.index_of.get(&id) {
            let existing = &mut self.groups[*index];
            if existing.entry.is_none() {
                existing.entry = entry;
            }
            return Some(*index);
        }
        let display_name = if !normalised.is_empty() {
            normalised
        } else if !title.is_empty() {
            title.to_owned()
        } else {
            "Window".to_owned()
        };
        self.index_of.insert(id.clone(), self.groups.len());
        self.discovery.insert(id.clone(), self.groups.len());
        self.groups.push(Group {
            id,
            entry,
            display_name,
            ..Group::default()
        });
        Some(self.groups.len() - 1)
    }
}

impl Grouper {
    /// Starts from the order a past run saw, so the dock comes back in the same order.
    pub fn with_observed_order(order: Vec<String>) -> Self {
        Self {
            observed_order: order,
            next_serial: 1,
            ..Self::default()
        }
    }

    pub fn observed_order(&self) -> &[String] {
        &self.observed_order
    }

    /// Every window gets a serial the first time the dock sees it. Serials only grow, so they give a creation order: a group sits
    /// where its newest window opened.
    pub fn serial(&mut self, window: WindowId) -> u64 {
        if self.next_serial == 0 {
            self.next_serial = 1;
        }
        let next = &mut self.next_serial;
        *self.serials.entry(window).or_insert_with(|| {
            let serial = *next;
            *next += 1;
            serial
        })
    }

    fn newest_serial(&mut self, windows: &[WindowId]) -> u64 {
        windows
            .iter()
            .map(|window| self.serial(*window))
            .max()
            .unwrap_or(0)
    }

    /// The identity a pin or an order entry names: a folder's id as it is, an application's entry id without `.desktop`.
    pub fn pin_identity(apps: &Apps, id: &str) -> String {
        if folders::is_folder_id(id) {
            return id.to_owned();
        }
        let id = bare(id);
        bare(apps.lookup(id).map_or(id, |entry| &entry.id)).to_owned()
    }

    /// Whether `group` is in the pinned section.
    pub fn is_pinned(apps: &Apps, pinned: &[String], group: &Group) -> bool {
        if group.folder {
            return true;
        }
        let identity = Self::pin_identity(apps, &group.identity());
        pinned.iter().any(|pin| *pin == identity)
    }

    /// Removes a group whose motion out is over; whether it was there and leaving.
    pub fn finish_exit(&mut self, id: &str) -> bool {
        let before = self.groups.len();
        self.groups
            .retain(|group| group.id != id || !group.exiting());
        self.exit_started.remove(id);
        self.groups.len() != before
    }

    /// The groups whose exit has taken longer than it may.
    pub fn overdue_exits(&self, now: Instant, limit: Duration) -> Vec<String> {
        self.groups
            .iter()
            .filter(|group| group.exiting())
            .filter(|group| {
                self.exit_started
                    .get(&group.id)
                    .is_none_or(|started| now.saturating_duration_since(*started) > limit)
            })
            .map(|group| group.id.clone())
            .collect()
    }

    /// Makes the groups again from `inputs`.
    pub fn refresh(&mut self, inputs: &Inputs<'_>, now: Instant) -> &[Group] {
        let previous = std::mem::take(&mut self.groups);
        let previous_ids: HashSet<&str> = previous.iter().map(|group| group.id.as_str()).collect();
        let observed: Vec<String> = if self.observed_order.is_empty() {
            previous.iter().map(|group| group.id.clone()).collect()
        } else {
            self.observed_order.clone()
        };

        let mut groups: Vec<Group> = Vec::new();
        let mut index_of: HashMap<String, usize> = HashMap::new();
        let mut discovery: HashMap<String, usize> = HashMap::new();
        let mut made = Made {
            groups: &mut groups,
            index_of: &mut index_of,
            discovery: &mut discovery,
            apps: inputs.apps,
        };
        for pin in inputs.pinned {
            made.add(pin, "", "");
        }
        let mut live: HashSet<WindowId> = HashSet::new();
        for window in inputs.windows {
            live.insert(window.id);
            let has_app_id = !window.app_id.is_empty();
            let associated = inputs.associations.get(&window.id);
            let title = window.title.trim();
            // A dialog is no tile, and neither is a window that says nothing about what it is.
            if window.child || (!has_app_id && title.is_empty() && associated.is_none()) {
                continue;
            }
            let fallback = match (has_app_id, associated) {
                (false, Some(group)) => group.clone(),
                _ => format!("window-{}", self.serial(window.id)),
            };
            if let Some(index) = made.add(&window.app_id, &fallback, title) {
                made.groups[index].windows.push(window.id);
            }
        }
        self.serials.retain(|window, _| live.contains(window));

        // Folder members are shown by their folder.
        let mut member_groups: HashMap<String, Group> = HashMap::new();
        let mut member_ids: HashSet<String> = HashSet::new();
        for folder in inputs.folders {
            for app in &folder.apps {
                let identity = Self::pin_identity(inputs.apps, app);
                member_ids.insert(identity.clone());
                if let Some(group) = groups
                    .iter()
                    .find(|group| Self::pin_identity(inputs.apps, &group.identity()) == identity)
                {
                    member_groups.insert(identity, group.clone());
                }
            }
        }
        for folder in inputs.folders {
            let windows: Vec<WindowId> = folder
                .apps
                .iter()
                .flat_map(|app| {
                    member_groups
                        .get(&Self::pin_identity(inputs.apps, app))
                        .map(|group| group.windows.clone())
                        .unwrap_or_default()
                })
                .collect();
            index_of.insert(folder.id.clone(), groups.len());
            discovery.insert(folder.id.clone(), groups.len());
            groups.push(Group {
                id: folder.id.clone(),
                windows,
                folder: true,
                ..Group::default()
            });
        }
        self.member_groups = member_groups;
        let known: HashSet<String> = index_of.keys().cloned().collect();

        let mut visible: Vec<Group> = groups
            .into_iter()
            .filter(|group| {
                group.folder
                    || !member_ids.contains(&Self::pin_identity(inputs.apps, &group.identity()))
            })
            .collect();

        let order_identities: Vec<String> = inputs
            .order
            .iter()
            .map(|id| Self::pin_identity(inputs.apps, id))
            .collect();
        struct Rank {
            pinned: bool,
            order: usize,
        }
        let ranks: HashMap<String, Rank> = visible
            .iter()
            .map(|group| {
                let identity = Self::pin_identity(inputs.apps, &group.identity());
                let order = inputs
                    .order
                    .iter()
                    .enumerate()
                    .position(|(index, id)| *id == group.id || order_identities[index] == identity)
                    .unwrap_or(inputs.order.len());
                (
                    group.id.clone(),
                    Rank {
                        pinned: group.folder || inputs.pinned.contains(&identity),
                        order,
                    },
                )
            })
            .collect();
        let open_order = self.open_order.clone();
        let position = |id: &str| {
            open_order
                .iter()
                .position(|other| other == id)
                .unwrap_or(open_order.len())
        };
        visible.sort_by(|a, b| {
            let (rank_a, rank_b) = (&ranks[&a.id], &ranks[&b.id]);
            rank_b
                .pinned
                .cmp(&rank_a.pinned)
                .then_with(|| {
                    // Running apps keep the order their windows opened in.
                    if rank_a.pinned {
                        std::cmp::Ordering::Equal
                    } else {
                        position(&a.id).cmp(&position(&b.id))
                    }
                })
                .then_with(|| rank_a.order.cmp(&rank_b.order))
                .then_with(|| {
                    let seen = |id: &str| {
                        observed
                            .iter()
                            .position(|other| other == id)
                            .unwrap_or(observed.len())
                    };
                    seen(&a.id).cmp(&seen(&b.id))
                })
                .then_with(|| discovery[&a.id].cmp(&discovery[&b.id]))
        });

        // A group that gained a window since the last pass moves behind every other running group, in the order its newest
        // windows opened. Until the dock is shown the serials are only recorded, so the saved order survives a restart.
        let mut bumped: Vec<(u64, String)> = Vec::new();
        for group in &visible {
            if group.folder || ranks[&group.id].pinned || group.exiting() {
                continue;
            }
            let newest = self.newest_serial(&group.windows);
            if inputs.startup_ready && newest > self.newest.get(&group.id).copied().unwrap_or(0) {
                bumped.push((newest, group.id.clone()));
            }
            self.newest.insert(group.id.clone(), newest);
        }
        if !bumped.is_empty() {
            bumped.sort();
            let mut moved: Vec<Group> = Vec::new();
            for (_, id) in &bumped {
                if let Some(index) = visible.iter().position(|group| group.id == *id) {
                    moved.push(visible.remove(index));
                }
            }
            visible.extend(moved);
        }
        if inputs.startup_ready {
            self.open_order = visible
                .iter()
                .filter(|group| !group.folder && !ranks[&group.id].pinned)
                .map(|group| group.id.clone())
                .collect();
        }

        for group in &mut visible {
            if let Some(before) = previous.iter().find(|other| other.id == group.id) {
                let discovered = group.windows.clone();
                group.windows.sort_by_key(|window| {
                    let kept = before.windows.iter().position(|other| other == window);
                    (
                        kept.unwrap_or(before.windows.len()),
                        discovered.iter().position(|other| other == window),
                    )
                });
            }
            if inputs.startup_ready && !previous_ids.contains(group.id.as_str()) {
                group.presence = Presence::Entering;
            }
        }

        let mut seen = observed;
        for group in &visible {
            if !seen.contains(&group.id) {
                seen.push(group.id.clone());
            }
        }
        self.observed_order = seen;

        // A departing group keeps its slot until its motion is over.
        if inputs.startup_ready {
            for (index, before) in previous.iter().enumerate() {
                if known.contains(&before.id) {
                    self.exit_started.remove(&before.id);
                    continue;
                }
                self.exit_started.entry(before.id.clone()).or_insert(now);
                visible.insert(
                    index.min(visible.len()),
                    Group {
                        id: before.id.clone(),
                        entry: before.entry.clone(),
                        display_name: before.display_name.clone(),
                        presence: Presence::Exiting,
                        folder: before.folder,
                        ..Group::default()
                    },
                );
            }
        }

        // The sections are cut apart without sorting again, so the saved order stays within each.
        let (pinned, running): (Vec<Group>, Vec<Group>) = visible
            .into_iter()
            .partition(|group| Self::is_pinned(inputs.apps, inputs.pinned, group));
        self.groups = pinned.into_iter().chain(running).collect();
        &self.groups
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bingux_ui::platform::apps::parse_entry;

    fn apps() -> Apps {
        let entry = |id: &str, name: &str| {
            parse_entry(
                id,
                &format!("[Desktop Entry]\nType=Application\nName={name}\nExec={name}\n"),
            )
            .expect("an entry")
        };
        Apps::new(&[
            entry("files.desktop", "Files"),
            entry("terminal.desktop", "Terminal"),
            entry("editor.desktop", "Editor"),
            entry("browser.desktop", "Browser"),
        ])
    }

    fn window(id: u64, app_id: &str) -> Window {
        Window {
            id: WindowId(id),
            app_id: app_id.to_owned(),
            title: format!("window {id}"),
            ..Window::default()
        }
    }

    fn strings(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    struct Setup {
        apps: Apps,
        pinned: Vec<String>,
        order: Vec<String>,
        folders: Vec<Folder>,
        windows: Vec<Window>,
        ready: bool,
        associations: BTreeMap<WindowId, String>,
    }

    impl Setup {
        fn new() -> Self {
            Self {
                apps: apps(),
                pinned: Vec::new(),
                order: Vec::new(),
                folders: Vec::new(),
                windows: Vec::new(),
                ready: true,
                associations: BTreeMap::new(),
            }
        }

        fn inputs(&self) -> Inputs<'_> {
            Inputs {
                pinned: &self.pinned,
                order: &self.order,
                folders: &self.folders,
                windows: &self.windows,
                apps: &self.apps,
                startup_ready: self.ready,
                associations: &self.associations,
            }
        }
    }

    fn ids(groups: &[Group]) -> Vec<&str> {
        groups.iter().map(|group| group.id.as_str()).collect()
    }

    #[test]
    fn pinned_apps_come_first_in_the_saved_order_then_running_ones_in_the_order_they_opened() {
        let mut setup = Setup::new();
        setup.pinned = strings(&["files", "terminal", "editor"]);
        setup.order = strings(&["terminal", "files"]);
        setup.windows = vec![window(1, "browser"), window(2, "gimp")];
        let mut grouper = Grouper::default();
        let now = Instant::now();
        let groups = grouper.refresh(&setup.inputs(), now);
        assert_eq!(
            ids(groups),
            ["terminal", "files", "editor", "browser", "gimp"]
        );
        assert!(groups[3].windows == [WindowId(1)]);
        assert_eq!(groups[4].display_name, "gimp");
        assert!(groups[4].entry.is_none());
    }

    #[test]
    fn a_new_window_moves_its_group_behind_the_running_ones_after_start_up() {
        let mut setup = Setup::new();
        setup.windows = vec![window(1, "browser"), window(2, "terminal")];
        setup.ready = false;
        let mut grouper = Grouper::default();
        let now = Instant::now();
        grouper.refresh(&setup.inputs(), now);
        setup.ready = true;
        grouper.refresh(&setup.inputs(), now);
        setup.windows.push(window(3, "browser"));
        let groups = grouper.refresh(&setup.inputs(), now);
        assert_eq!(ids(groups), ["terminal", "browser"]);
        assert!(!groups[0].entering());
    }

    #[test]
    fn a_group_that_appears_after_start_up_enters_and_one_that_goes_leaves_in_its_slot() {
        let mut setup = Setup::new();
        let now = Instant::now();
        let mut grouper = Grouper::default();
        setup.windows = vec![window(1, "browser")];
        grouper.refresh(&setup.inputs(), now);
        setup.windows = vec![window(1, "browser"), window(2, "terminal")];
        let groups = grouper.refresh(&setup.inputs(), now);
        assert!(!groups[0].entering());
        assert!(groups[1].entering());
        setup.windows = vec![window(2, "terminal")];
        let groups = grouper.refresh(&setup.inputs(), now);
        assert_eq!(ids(groups), ["browser", "terminal"]);
        assert!(groups[0].exiting());
        assert!(groups[0].windows.is_empty());
        assert!(grouper.finish_exit("browser"));
        assert_eq!(ids(&grouper.groups), ["terminal"]);
        assert!(!grouper.finish_exit("terminal"));
    }

    #[test]
    fn nothing_enters_before_the_dock_is_shown() {
        let mut setup = Setup::new();
        setup.ready = false;
        setup.windows = vec![window(1, "browser")];
        let mut grouper = Grouper::default();
        let groups = grouper.refresh(&setup.inputs(), Instant::now());
        assert!(!groups[0].entering());
    }

    #[test]
    fn a_dialog_and_a_window_that_says_nothing_are_no_tiles() {
        let mut setup = Setup::new();
        let mut dialog = window(2, "browser");
        dialog.child = true;
        let mut blank = window(3, "");
        blank.title = "  ".to_owned();
        setup.windows = vec![window(1, "browser"), dialog, blank];
        let mut grouper = Grouper::default();
        let groups = grouper.refresh(&setup.inputs(), Instant::now());
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].windows, [WindowId(1)]);
    }

    #[test]
    fn a_window_with_no_app_id_makes_a_group_of_its_own_or_joins_the_launch_it_belongs_to() {
        let mut setup = Setup::new();
        let mut nameless = window(7, "");
        nameless.title = "Untitled".to_owned();
        setup.windows = vec![nameless.clone()];
        let mut grouper = Grouper::default();
        let groups = grouper.refresh(&setup.inputs(), Instant::now());
        assert_eq!(groups[0].id, "window-1");
        assert_eq!(groups[0].display_name, "Untitled");
        setup.associations.insert(WindowId(7), "editor".to_owned());
        let mut grouper = Grouper::default();
        let groups = grouper.refresh(&setup.inputs(), Instant::now());
        assert_eq!(groups[0].id, "editor");
    }

    #[test]
    fn folder_members_are_hidden_and_the_folder_holds_their_windows() {
        let mut setup = Setup::new();
        setup.pinned = strings(&["files", "terminal", "editor"]);
        setup.order = strings(&["folder:1", "editor"]);
        setup.folders = vec![Folder {
            id: "folder:1".to_owned(),
            name: "Work".to_owned(),
            color: "blue".to_owned(),
            apps: strings(&["files", "terminal"]),
        }];
        setup.windows = vec![window(1, "terminal")];
        let mut grouper = Grouper::default();
        let groups = grouper.refresh(&setup.inputs(), Instant::now());
        assert_eq!(ids(groups), ["folder:1", "editor"]);
        assert_eq!(groups[0].windows, [WindowId(1)]);
        assert!(groups[0].folder);
        assert!(grouper.member_groups.contains_key("terminal"));
    }

    #[test]
    fn an_unpinned_group_is_the_only_one_in_its_section_so_a_pin_ends_in_the_first() {
        let mut setup = Setup::new();
        setup.pinned = strings(&["files"]);
        setup.windows = vec![window(1, "files"), window(2, "browser")];
        let mut grouper = Grouper::default();
        let groups = grouper.refresh(&setup.inputs(), Instant::now());
        assert_eq!(ids(groups), ["files", "browser"]);
        assert!(Grouper::is_pinned(&setup.apps, &setup.pinned, &groups[0]));
        assert!(!Grouper::is_pinned(&setup.apps, &setup.pinned, &groups[1]));
    }

    #[test]
    fn a_slot_that_leaves_too_slowly_is_overdue() {
        let mut setup = Setup::new();
        let mut grouper = Grouper::default();
        let now = Instant::now();
        setup.windows = vec![window(1, "browser")];
        grouper.refresh(&setup.inputs(), now);
        setup.windows.clear();
        grouper.refresh(&setup.inputs(), now);
        assert!(grouper.overdue_exits(now, EXIT_LIMIT).is_empty());
        assert_eq!(
            grouper.overdue_exits(now + EXIT_LIMIT + Duration::from_millis(1), EXIT_LIMIT),
            ["browser"]
        );
    }
}
