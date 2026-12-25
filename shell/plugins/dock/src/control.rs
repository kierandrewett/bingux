//! What a script asks of the dock (`binguxctl dock`, `binguxctl apps launch`): the tiles as a list, and the operations a person
//! has on a tile, done to a tile by its id.
//!
//! The plugin exports them as `dock::list`, `dock::pin`, `dock::unpin`, `dock::move`, `dock::launch`, `dock::activate` and
//! `dock::launch_app`, and answers the JSON these functions make. Every operation is the one the pointer reaches (pin and unpin
//! of the app menu, the drag that reorders, a launch from the menu, a click on a tile), so the tiles' motion, the launch feedback
//! and the saved layout are what a pointer would have made.

use std::time::Instant;

use serde_json::{Value, json};

use crate::dock::Dock;
use crate::effects::Intent;
use crate::folders;
use crate::groups::Group;
use crate::windows::{Act, WindowId};

/// The answer of an operation that is done: `{"ok":true}`.
pub fn done() -> Value {
    json!({ "ok": true })
}

impl Dock {
    /// The tiles that are on the dock now, in order: a tile that is going out is not one.
    fn listed(&self) -> Vec<&Group> {
        self.groups()
            .iter()
            .filter(|group| !group.exiting())
            .collect()
    }

    /// The name a tile is called by: a folder's, an application's, or what a window of an application with no entry is called.
    fn tile_name(&self, group: &Group) -> String {
        if group.folder {
            return folders::find(&self.prefs().layout.folders, &group.id)
                .map_or_else(|| "Folder".to_owned(), |folder| folder.name.clone());
        }
        self.display_name(group)
    }

    /// `dock::list`: every tile with its place, its name, whether it is pinned and how many windows it holds.
    pub fn control_list(&self) -> Value {
        let apps: Vec<Value> = self
            .listed()
            .into_iter()
            .enumerate()
            .map(|(index, group)| {
                json!({
                    "id": group.id,
                    "name": self.tile_name(group),
                    "index": index,
                    "pinned": self.is_pinned(group),
                    "windows": group.windows.len(),
                })
            })
            .collect();
        json!({ "apps": apps })
    }

    fn listed_group(&self, id: &str) -> Result<Group, String> {
        self.listed()
            .into_iter()
            .find(|group| group.id == id)
            .cloned()
            .ok_or_else(|| "Dock item no longer exists".to_owned())
    }

    /// `dock::layout`: the layout the dock holds, as the QML's `snapshotLayout` answered it (`Dock.qml:717-726`): the pins, the
    /// saved order and the pinned tiles with their desktop ids. `ready` is false until the first tiles are made
    /// (`appGroupsInitialised`), and the layout is not one a person has chosen before then.
    pub fn control_layout(&self) -> Value {
        let applications: Vec<Value> = self
            .groups()
            .iter()
            .filter(|group| self.is_pinned(group))
            .map(|group| {
                json!({
                    "id": group.id,
                    "desktopId": group.entry.as_ref().map_or(group.id.as_str(), |entry| entry.id.as_str()),
                })
            })
            .collect();
        json!({
            "ready": self.is_ready(),
            "pinnedApps": self.prefs().layout.pinned,
            "order": self.prefs().layout.order,
            "applications": applications,
        })
    }

    /// `dock::windows`: every window the dock follows, with its node's id in the compositor's tree (a number of its own, not the one `gnoblinctl window list` shows; `dock::tile` takes it), its app id,
    /// its title, whether it has the keyboard and whether it is minimised. A dialog of another window is not one.
    pub fn control_windows(&self) -> Value {
        let windows: Vec<Value> = self
            .tracker
            .windows()
            .filter(|window| !window.child)
            .map(|window| {
                json!({
                    "id": window.id.0.to_string(),
                    "appId": window.app_id,
                    "title": window.title,
                    "active": window.focused,
                    "minimized": window.minimised,
                })
            })
            .collect();
        json!({ "windows": windows })
    }

    /// `dock::tile`: where the icon of the tile that holds a window is, in global logical pixels, as `{"ok": true, "x", "y", "width",
    /// "height"}`: the place a window that is minimised goes to and one that is brought back comes from. The icon is the tile less
    /// its padding. `{"ok": false, "error"}` when the dock is empty, has no tile for the window, or its tile is not in the row (the
    /// window's app is in a folder).
    pub fn control_tile(&self, window: WindowId, now: Instant) -> Value {
        let refuse = |error: &str| json!({ "ok": false, "error": error });
        if !self.visible() {
            return refuse("The dock is not showing");
        }
        let Some(group) = self
            .grouper
            .groups
            .iter()
            .find(|group| group.windows.contains(&window))
        else {
            return refuse("No tile holds the window");
        };
        let Some(place) = self.tile_place(&group.id, now) else {
            return refuse("The tile is not in the dock");
        };
        let inset = (place.width - self.icon_size()) / 2.0;
        json!({
            "ok": true,
            "x": place.x + inset,
            "y": place.y + inset,
            "width": self.icon_size(),
            "height": self.icon_size(),
        })
    }

    /// `dock::pin` and `dock::unpin`.
    ///
    /// # Errors
    ///
    /// The tile is gone, a tile with no desktop entry is pinned, or a folder's app is unpinned through the folder.
    pub fn control_pin(&mut self, id: &str, pinned: bool, now: Instant) -> Result<Value, String> {
        let group = self.listed_group(id)?;
        if pinned && group.entry.is_none() {
            return Err("This app has no desktop entry".to_owned());
        }
        if !pinned && group.folder {
            return Err("Ungroup the folder before unpinning its apps".to_owned());
        }
        self.set_pinned(id, pinned, now);
        Ok(done())
    }

    /// `dock::move`: the tile goes to `destination` in the list of [`control_list`](Self::control_list), within its section.
    ///
    /// # Errors
    ///
    /// The tile is gone, the place is off the dock, or it is in the other section than the tile (pinned or not).
    pub fn control_move(
        &mut self,
        id: &str,
        destination: usize,
        now: Instant,
    ) -> Result<Value, String> {
        let group = self.listed_group(id)?;
        let target = self
            .listed()
            .get(destination)
            .map(|target| (*target).clone())
            .ok_or_else(|| "Invalid dock position".to_owned())?;
        if self.is_pinned(&group) != self.is_pinned(&target) {
            return Err("Pin or unpin the app before moving it across dock sections".to_owned());
        }
        // The model counts the tiles that are going out too; the place a script names is among the ones listed.
        let place = self
            .groups()
            .iter()
            .position(|other| other.id == target.id)
            .ok_or_else(|| "Invalid dock position".to_owned())?;
        self.move_group(id, place, None, now);
        Ok(done())
    }

    /// `dock::launch`: a new window of the app, or the folder opened.
    ///
    /// # Errors
    ///
    /// The tile is gone or has no desktop entry to start.
    pub fn control_launch(&mut self, id: &str, now: Instant) -> Result<Value, String> {
        let group = self.listed_group(id)?;
        if group.folder {
            self.open_folder(id, Intent::Plain, now);
        } else if group.entry.is_some() {
            self.launch(id, true, now);
        } else {
            return Err("This app has no desktop entry".to_owned());
        }
        Ok(done())
    }

    /// `dock::activate`: the folder opened, or the app's window brought back and raised, or the app started when it has none.
    ///
    /// # Errors
    ///
    /// The tile is gone, or has no window and no desktop entry.
    pub fn control_activate(&mut self, id: &str, now: Instant) -> Result<Value, String> {
        let group = self.listed_group(id)?;
        if group.folder {
            self.open_folder(id, Intent::Plain, now);
        } else if let Some(window) = self.tracker.preferred_window(&group.windows) {
            self.act(vec![Act::Minimise(window, false), Act::Activate(window)]);
        } else if group.entry.is_some() {
            self.launch(id, false, now);
        } else {
            return Err("This app cannot be launched".to_owned());
        }
        Ok(done())
    }

    /// `dock::launch_app`: starts an installed application by its desktop id (with or without `.desktop`), whether or not the
    /// dock shows it, with the dock's launch feedback. `new_window` asks for the application's `new-window` action.
    ///
    /// # Errors
    ///
    /// No installed application has the id.
    pub fn control_launch_app(
        &mut self,
        id: &str,
        new_window: bool,
        now: Instant,
    ) -> Result<Value, String> {
        let wanted = crate::apps::bare(id);
        let entry = self
            .apps
            .by_id(wanted)
            .cloned()
            .ok_or_else(|| "Installed application not found; use apps list".to_owned())?;
        let group = self
            .groups()
            .iter()
            .find(|group| group.entry.as_ref().is_some_and(|held| held.id == entry.id))
            .cloned()
            .unwrap_or_else(|| Group {
                id: entry.group_id(),
                entry: Some(entry.clone()),
                ..Group::default()
            });
        self.launch_group(group, new_window, now);
        Ok(json!({ "ok": true, "pending": true, "id": entry.id }))
    }
}
