//! The folder edits the dock makes (`Dock.qml:95-247, 937-953`): each reads the saved layout, applies one operation of the folder
//! model and saves the result, or changes nothing when the model refuses it.

use std::time::Instant;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::dock::Dock;
use crate::effects::Place;
use crate::foldercard::{CardApp, CardData};
use crate::folders::{self, Layout, Spec};
use crate::groups::{Group, Grouper};

impl Dock {
    fn apply_edit(&mut self, next: Option<Layout>, now: Instant) -> bool {
        let Some(next) = next else {
            return false;
        };
        self.save(next, now);
        true
    }

    fn with_identity<T>(&self, run: impl FnOnce(&Layout, &dyn Fn(&str) -> String) -> T) -> T {
        let layout = self.saved_layout();
        let apps = self.apps.clone();
        let identity = move |id: &str| Grouper::pin_identity(&apps, id);
        run(&layout, &identity)
    }

    /// Dissolves folders an older file can hold: empty ones and ones with a single app (`pruneFolders`).
    pub fn prune_folders(&mut self, now: Instant) {
        let layout = self.saved_layout();
        let next = self.with_identity(|layout, identity| folders::normalise(layout, identity));
        if next != layout {
            self.apply_edit(Some(next), now);
        }
    }

    /// The desktop entry id a drag of group `id` carries, if it is an app with an entry.
    fn entry_id(&self, group: &str) -> Option<String> {
        let group = self.group(group)?;
        group.entry.as_ref().map(|entry| entry.id.clone())
    }

    /// Drops an app into a folder at `index` (the end when `None`).
    pub fn add_to_folder(
        &mut self,
        group: &str,
        folder: &str,
        index: Option<usize>,
        now: Instant,
    ) -> bool {
        let Some(entry) = self.entry_id(group) else {
            return false;
        };
        let next = self.with_identity(|layout, identity| {
            folders::add_to(layout, identity, folder, &entry, index)
        });
        self.apply_edit(next, now)
    }

    /// Makes a folder of the app dropped and the one it was dropped on, in the accent's colour, and opens it
    /// (`createFolder`).
    pub fn create_folder(&mut self, source: &str, target: &str, now: Instant) -> bool {
        let (Some(source_entry), Some(target_entry)) =
            (self.entry_id(source), self.entry_id(target))
        else {
            return false;
        };
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_millis() as u64);
        let id = folders::new_id(&self.prefs.layout.folders, stamp);
        let visible: Vec<String> = self
            .grouper
            .groups
            .iter()
            .filter(|group| !group.exiting())
            .map(|group| {
                if group.folder {
                    group.id.clone()
                } else {
                    Grouper::pin_identity(&self.apps, &group.identity())
                }
            })
            .collect();
        let colour = self.accent.clone();
        let spec = Spec {
            id: &id,
            name: folders::DEFAULT_NAME,
            color: &colour,
            source: &source_entry,
            target: &target_entry,
            visible: &visible,
        };
        let next = self.with_identity(|layout, identity| folders::create(layout, identity, &spec));
        if !self.apply_edit(next, now) {
            return false;
        }
        self.folder.set_open(Some(id));
        true
    }

    /// Takes an app out of a folder; `slot` is where in the saved order it lands, or after the folder.
    pub fn remove_from_folder(
        &mut self,
        folder: &str,
        app: &str,
        slot: Option<usize>,
        now: Instant,
    ) -> bool {
        let next = self.with_identity(|layout, identity| {
            folders::remove_from(layout, identity, folder, app, slot)
        });
        self.apply_edit(next, now)
    }

    pub fn move_in_folder(&mut self, folder: &str, app: &str, index: usize, now: Instant) -> bool {
        let next = self.with_identity(|layout, identity| {
            folders::reorder(layout, identity, folder, app, index)
        });
        self.apply_edit(next, now)
    }

    pub fn rename_folder(&mut self, folder: &str, name: &str, now: Instant) -> bool {
        let next = folders::rename(&self.saved_layout(), folder, name);
        self.apply_edit(next, now)
    }

    pub fn recolour_folder(&mut self, folder: &str, colour: &str, now: Instant) -> bool {
        let next = folders::recolour(&self.saved_layout(), folder, colour);
        self.apply_edit(next, now)
    }

    pub fn ungroup_folder(&mut self, folder: &str, now: Instant) -> bool {
        if self.folder.open_id() == Some(folder) {
            self.close_folder();
        }
        let next =
            self.with_identity(|layout, identity| folders::ungroup(layout, identity, folder));
        self.apply_edit(next, now)
    }

    /// An app of the open card is dragged out of it: the folder tile at `x` along the output lights up as a drop target; pass
    /// `None` to clear it (`updateMemberDrag`).
    pub fn member_drag(&mut self, over: Option<(f64, f64)>, now: Instant) {
        let target = over.and_then(|(x, y)| self.folder_tile_at(x, y, now));
        self.folder.set_member_drop(target);
    }

    /// The folder tile under a point of the output, other than the open one.
    fn folder_tile_at(&self, x: f64, y: f64, now: Instant) -> Option<String> {
        let surface = self.surface_rect(now);
        if y < surface.y {
            return None;
        }
        let open = self.folder.open_id();
        self.grouper
            .groups
            .iter()
            .filter(|group| group.folder && !group.exiting() && Some(group.id.as_str()) != open)
            .find(|group| {
                self.tile_place(&group.id, now)
                    .is_some_and(|place| x >= place.x && x < place.x + place.width)
            })
            .map(|group| group.id.clone())
    }

    /// The app dropped outside the card: onto a folder tile it joins that folder, on the dock's row it takes that place, anywhere
    /// else it goes just after its folder (`finishMemberDrag`).
    pub fn finish_member_drag(
        &mut self,
        folder: &str,
        app: &str,
        x: f64,
        y: f64,
        now: Instant,
    ) -> bool {
        let target = self.folder.take_member_drop();
        if let Some(target) = target {
            let next = self.with_identity(|layout, identity| {
                folders::add_to(layout, identity, &target, app, None)
            });
            return self.apply_edit(next, now);
        }
        let over_dock = y >= self.surface_rect(now).y;
        let slot = if over_dock {
            self.order_slot_at(x, now)
        } else {
            None
        };
        self.remove_from_folder(folder, app, slot, now)
    }

    /// Where in the saved order an app dropped at `x` goes: before the first pinned tile whose centre is to the right
    /// (`orderSlotAt`).
    fn order_slot_at(&self, x: f64, now: Instant) -> Option<usize> {
        let order = &self.prefs.layout.order;
        for group in &self.grouper.groups {
            if group.exiting() || !self.is_pinned(group) {
                continue;
            }
            let Some(place) = self.tile_place(&group.id, now) else {
                continue;
            };
            if x >= place.centre() {
                continue;
            }
            let identity = if group.folder {
                group.id.clone()
            } else {
                Grouper::pin_identity(&self.apps, &group.identity())
            };
            if let Some(slot) = order
                .iter()
                .position(|entry| Grouper::pin_identity(&self.apps, entry) == identity)
            {
                return Some(slot);
            }
        }
        (self.pinned_count() > 0).then_some(order.len())
    }
}

impl Dock {
    /// The group of an app of a folder: the one running, else one made of its desktop entry (`memberGroup`).
    fn member_group(&self, app: &str) -> Option<Group> {
        let identity = Grouper::pin_identity(&self.apps, app);
        if let Some(group) = self.grouper.member_groups.get(&identity) {
            return Some(group.clone());
        }
        let entry = self.apps.lookup(app).cloned()?;
        Some(Group {
            id: entry.group_id(),
            entry: Some(entry),
            ..Group::default()
        })
    }

    /// What an app of a folder is called (`memberPresentation`).
    fn member_label(&self, app: &str) -> String {
        let identity = Grouper::pin_identity(&self.apps, app);
        let entry = self.member_group(app).and_then(|group| group.entry);
        let (label, icon) = entry.as_ref().map_or_else(
            || (app.to_owned(), "application-x-executable".to_owned()),
            |entry| (entry.name.clone(), entry.icon.clone()),
        );
        self.prefs.presentation(&identity, &label, &icon).label
    }

    /// What the card of folder `id` shows: its apps with their state. `dock_drag` is the dragged tile of the dock, over the card.
    pub fn folder_card_data(&self, id: &str) -> Option<CardData> {
        let folder = folders::find(&self.prefs.layout.folders, id)?;
        let apps = folder
            .apps
            .iter()
            .map(|app| CardApp {
                id: app.clone(),
                icon: self.member_icon(app),
                name: self.member_label(app),
                active: self.member_active(app),
                windows: self
                    .member_group(app)
                    .map(|group| {
                        group
                            .windows
                            .iter()
                            .map(|window| {
                                (
                                    *window,
                                    self.tracker
                                        .window(*window)
                                        .is_some_and(|window| window.focused),
                                )
                            })
                            .collect()
                    })
                    .unwrap_or_default(),
            })
            .collect();
        Some(CardData {
            name: folder.name.clone(),
            colour: folder.color.clone(),
            apps,
            dock_icon: self.icon,
            dock_drag: None,
            drop_index: None,
        })
    }

    /// Where the apps fly from when the card opens: each mini icon of the folder's tile (its left, top and side, on the output),
    /// and for an app the tile does not show a fifth of the icon at its middle (`prepareFlight`).
    pub fn folder_flight(&self, id: &str, now: Instant) -> Vec<(f64, f64, f64)> {
        let Some(folder) = folders::find(&self.prefs.layout.folders, id) else {
            return Vec::new();
        };
        let Some(tile) = self.tile_place(id, now) else {
            return Vec::new();
        };
        let size = self.icon;
        let preview = folders::preview(folder.apps.len(), size as f32);
        let columns = preview.columns.max(1);
        let cells = preview.shown + usize::from(preview.more > 0);
        let inset = size * 0.1;
        let gap = (size * 0.05).max(2.0);
        let cell = (size - inset * 2.0 - gap * (columns as f64 - 1.0)) / columns as f64;
        let spare = columns as f64 - cells.div_ceil(columns) as f64;
        let origin = (
            tile.x + (tile.width - size) / 2.0,
            tile.y + (tile.height - size) / 2.0,
        );
        (0..folder.apps.len().min(folders::PAGE_SIZE))
            .map(|index| {
                if index < preview.shown {
                    (
                        origin.0 + inset + (index % columns) as f64 * (cell + gap),
                        origin.1 + inset + ((index / columns) as f64 + spare / 2.0) * (cell + gap),
                        cell,
                    )
                } else {
                    let small = size * 0.2;
                    (
                        origin.0 + (size - small) / 2.0,
                        origin.1 + (size - small) / 2.0,
                        small,
                    )
                }
            })
            .collect()
    }

    /// The folder's tile on the output.
    pub fn folder_tile(&self, id: &str, now: Instant) -> Option<Place> {
        self.tile_place(id, now)
    }

    /// An app of an open folder was chosen: it is started, or its window comes or goes as a click on a tile does (`toggleGroup`).
    pub fn toggle_member(&mut self, app: &str, now: Instant) {
        let Some(group) = self.member_group(app) else {
            return;
        };
        match self.tracker.toggle(&group.id, &group.windows) {
            Some(acts) => self.act(acts),
            None => self.launch_group(group, false, now),
        }
    }
}
