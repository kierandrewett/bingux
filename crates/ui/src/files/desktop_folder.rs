//! The desktop: a folder whose files lie on a free grid.
//!
//! [`DesktopFolder`] is the root a shell mounts over the desktop of an output. It reads the folder through [`use_directory`] (so a
//! change from outside shows at once, the loader follows the folder with inotify), shows it with the file view arranged on a free
//! grid ([`FileView::arranged`]), and turns the view's double click or Enter into a call of the host, which starts the file.
//! A `.desktop` file that names an application is drawn as that application (its icon and name, [`Launcher`]).
//!
//! Where the files lie, what a double click starts and what the empty desktop's menu holds are the host's: they come in as props and
//! go out as handlers, so the component keeps no file of its own.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::SystemTime;

use bingux_files::listing::{Listing, View};
use bingux_files::{Selection, Sort};
use freya::prelude::*;

use super::actions::Capabilities;
use super::arrange::{Arrangement, Cell, Launcher};
use super::directory::{Load, Where, use_directory};
use super::view::FileView;
use crate::platform::apps::parse_entry;
use crate::task::use_resource;

/// The files of a folder on a free grid; see the module documentation.
#[derive(PartialEq)]
pub struct DesktopFolder {
    folder: PathBuf,
    icon_px: u16,
    cells: State<Arc<BTreeMap<String, Cell>>>,
    on_place: EventHandler<Vec<(String, Cell)>>,
    on_background_menu: EventHandler<(f32, f32)>,
    on_activate: EventHandler<PathBuf>,
}

impl DesktopFolder {
    /// The desktop in `folder`, with the cells the host remembers for its files, by name.
    pub fn new(folder: PathBuf, cells: State<Arc<BTreeMap<String, Cell>>>) -> Self {
        DesktopFolder {
            folder,
            icon_px: 64,
            cells,
            on_place: EventHandler::new(|_: Vec<(String, Cell)>| {}),
            on_background_menu: EventHandler::new(|_: (f32, f32)| {}),
            on_activate: EventHandler::new(|_: PathBuf| {}),
        }
    }

    /// The size of the icons: one of the grid's levels (48, 64, 96, 128 or 192 px). The default is 64.
    pub fn icon_px(mut self, icon_px: u16) -> Self {
        self.icon_px = icon_px;
        self
    }

    /// Files were moved to a cell, or put in one for the first time: [`Arrangement::on_place`].
    pub fn on_place(mut self, handler: impl Into<EventHandler<Vec<(String, Cell)>>>) -> Self {
        self.on_place = handler.into();
        self
    }

    /// The menu of the empty desktop was asked for at a window point: [`Arrangement::on_background_menu`].
    pub fn on_background_menu(mut self, handler: impl Into<EventHandler<(f32, f32)>>) -> Self {
        self.on_background_menu = handler.into();
        self
    }

    /// A file was double clicked, or Enter was pressed on it: start it.
    pub fn on_activate(mut self, handler: impl Into<EventHandler<PathBuf>>) -> Self {
        self.on_activate = handler.into();
        self
    }
}

/// What the launchers of a folder are, read off the UI thread: the `.desktop` files that name an application.
fn read_launchers(
    files: Vec<(PathBuf, Option<SystemTime>)>,
) -> Result<Vec<(PathBuf, Launcher)>, String> {
    let mut found = Vec::new();
    for (path, _) in files {
        let Ok(text) = crate::runtime::read_to_string(&path) else {
            continue;
        };
        let id = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        if let Some(entry) = parse_entry(&id, &text) {
            found.push((
                path,
                Launcher {
                    name: entry.name,
                    icon: entry.icon,
                },
            ));
        }
    }
    Ok(found)
}

impl Component for DesktopFolder {
    fn render(&self) -> impl IntoElement {
        let place = Where::Folder(self.folder.clone());
        let (directory, _reload) = use_directory(&place);
        let listing = match directory.read(&place) {
            Load::Ready(listing) => listing,
            Load::Loading | Load::Failed(_) => Arc::new(Listing::new(self.folder.clone())),
        };
        let level = use_state({
            let px = self.icon_px;
            move || px
        });
        if *level.peek() != self.icon_px {
            let mut level = level;
            level.set(self.icon_px);
        }
        let selection = use_state(Selection::default);
        let order = Arc::new(listing.select(&View {
            show_hidden: false,
            filter: None,
            directories_only: false,
            sort: Sort::default(),
        }));

        // The launchers among the files: read again when one is added, removed or written.
        let launcher_files: Vec<(PathBuf, Option<SystemTime>)> = order
            .iter()
            .map(|index| &listing.entries[*index])
            .filter(|entry| !entry.is_dir() && entry.name.ends_with(".desktop"))
            .map(|entry| (entry.path.clone(), entry.modified))
            .collect();
        let launchers = use_resource(launcher_files, read_launchers);
        let launchers: Arc<HashMap<PathBuf, Launcher>> = Arc::new(
            launchers
                .with(|resource| resource.value().cloned())
                .unwrap_or_default()
                .into_iter()
                .collect(),
        );

        let arrangement = Arrangement::new((*self.cells.read()).clone())
            .launchers(launchers)
            .on_place(self.on_place.clone())
            .on_background_menu(self.on_background_menu.clone());
        let on_activate = self.on_activate.clone();
        let entries = listing.clone();
        let view = FileView::new(listing.clone(), order, selection)
            .icon_px(level)
            .multiple(true)
            .caps(Capabilities::DESKTOP)
            .thumbnails(listing.mount.thumbnails())
            .arranged(arrangement)
            .on_activate(move |index: usize| {
                if let Some(entry) = entries.entries.get(index) {
                    on_activate.call(entry.path.clone());
                }
            });
        Element::from(view)
    }
}
