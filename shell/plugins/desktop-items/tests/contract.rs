//! Contract tests of the desktop-items plugin: its surface library against Gnoblin's test compositor, over a real folder, with a
//! world that records what it is asked to start and say.
//!
//! They assert what pixels cannot show: the surface on each output (its band and input), what a double click starts, where a
//! file is remembered, what a drag does to its place, what a right press on the empty desktop asks of the wallpaper, and a
//! launcher written for an application carried out of the dock. The compositor applies the real write rules.
#![allow(clippy::type_complexity)]
#[path = "../../../host/tests/support/mod.rs"]
mod support;

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use bingux_shell_desktop_items::config::{Config, Outputs};
use bingux_shell_desktop_items::store::Store;
use bingux_shell_desktop_items::{DesktopItems, World};
use bingux_shell_host::desktop::{Dropped, MenuAt};
use gnoblin_tree_client::tree_mirror::MirrorValue;
use support::Rig;

const ONE: u64 = 40;
const TWO: u64 = 41;

#[derive(Default)]
struct Recorded {
    started: RefCell<Vec<Vec<String>>>,
    menus: RefCell<Vec<MenuAt>>,
    warnings: RefCell<Vec<String>>,
}

impl World for Recorded {
    fn start(&self, command: &[String]) {
        self.started.borrow_mut().push(command.to_vec());
    }

    fn say_menu(&self, at: &MenuAt) {
        self.menus.borrow_mut().push(at.clone());
    }

    fn warn(&self, message: &str) {
        self.warnings.borrow_mut().push(message.to_owned());
    }
}

struct Setup {
    rig: Rig,
    items: DesktopItems,
    world: Rc<Recorded>,
    folder: tempfile::TempDir,
    state: PathBuf,
    _state_dir: tempfile::TempDir,
}

fn setup(
    outputs: &[(u64, &str, (f64, f64, f64, f64), f64)],
    config: Config,
    files: &[&str],
) -> Setup {
    let folder = tempfile::tempdir().expect("a folder");
    for name in files {
        let path = folder.path().join(name);
        if name.ends_with('/') {
            std::fs::create_dir_all(&path).expect("a folder");
        } else {
            std::fs::write(&path, "x\n").expect("a file");
        }
    }
    let state_dir = tempfile::tempdir().expect("a folder");
    let state = state_dir.path().join("desktop-items.json");
    let (store, _) = Store::load(Some(state.clone()));
    let world = Rc::new(Recorded::default());
    let items = DesktopItems::new(
        config,
        folder.path().to_path_buf(),
        Rc::new(store),
        world.clone(),
    );
    let mut rig = Rig::new(outputs);
    items.install(&mut rig.shell);
    rig.start();
    rig.turn();
    Setup {
        rig,
        items,
        world,
        folder,
        state,
        _state_dir: state_dir,
    }
}

fn one_output(files: &[&str]) -> Setup {
    setup(
        &[(ONE, "DP-1", (0.0, 0.0, 1280.0, 720.0), 1.0)],
        Config::default(),
        files,
    )
}

impl Setup {
    /// Takes turns, with real time between them for the folder's reader, until `done` holds.
    fn wait(&mut self, what: &str, done: impl Fn(&Setup) -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while !done(self) {
            assert!(Instant::now() < end, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(5));
            self.rig.advance(Duration::from_millis(16));
        }
    }

    fn surface(&self) -> support_nid::Nid {
        self.rig.node("bingux-desktop-items DP-1")
    }

    fn press_at(&mut self, x: f64, y: f64, button: u64) {
        let node = self.surface();
        self.rig.comp.pointer(node.0, "motion", x, y, 0);
        self.rig.turn();
        self.rig.comp.pointer(node.0, "press", x, y, button);
        self.rig.turn();
    }

    fn release_at(&mut self, x: f64, y: f64, button: u64) {
        let node = self.surface();
        self.rig.comp.pointer(node.0, "release", x, y, button);
        self.rig.turn();
    }

    fn click(&mut self, x: f64, y: f64) {
        self.press_at(x, y, 0x110);
        self.release_at(x, y, 0x110);
    }

    /// The cell of a file as the plugin remembers it.
    fn cell(&self, name: &str) -> Option<(u32, u32)> {
        self.items.cells("primary").get(name).copied()
    }
}

mod support_nid {
    pub use bingux_shell_host::Nid;
}

/// Where the middle of the tile in cell (`column`, `line`) is, at 64 px icons: 96 wide with 8 px between, 8 px from the edge.
fn middle(column: u32, line: u32) -> (f64, f64) {
    (
        8.0 + f64::from(column) * 104.0 + 48.0,
        8.0 + f64::from(line) * (tile_height() + 8.0) + 40.0,
    )
}

/// The height of a tile at 64 px: the inset, the icon, the gap, the name's line and the inset (`Metrics::tile_height`).
fn tile_height() -> f64 {
    12.0 + 64.0 + 4.0 + 28.0 + 12.0
}

#[test]
fn the_surface_is_in_the_background_band_on_the_primary_output_only() {
    let setup = setup(
        &[
            (ONE, "DP-1", (0.0, 0.0, 1280.0, 720.0), 1.0),
            (TWO, "DP-2", (1280.0, 0.0, 1280.0, 720.0), 1.0),
        ],
        Config::default(),
        &[],
    );
    let node = setup.rig.node("bingux-desktop-items DP-1");
    assert_eq!(
        setup.rig.comp.value(node.0, "band"),
        Some(MirrorValue::Text("background".to_owned()))
    );
    assert_eq!(
        setup.rig.comp.value(node.0, "input"),
        Some(MirrorValue::Bool(true)),
        "a click on a file or the empty desktop reaches it"
    );
    assert!(
        setup.rig.comp.named("bingux-desktop-items DP-2").is_none(),
        "the files show on the primary output only"
    );
}

#[test]
fn outputs_all_puts_a_surface_on_every_output() {
    let setup = setup(
        &[
            (ONE, "DP-1", (0.0, 0.0, 1280.0, 720.0), 1.0),
            (TWO, "DP-2", (1280.0, 0.0, 1280.0, 720.0), 1.0),
        ],
        Config {
            outputs: Outputs::All,
            ..Config::default()
        },
        &[],
    );
    assert!(setup.rig.comp.named("bingux-desktop-items DP-1").is_some());
    assert!(setup.rig.comp.named("bingux-desktop-items DP-2").is_some());
}

#[test]
fn files_the_folder_holds_are_given_cells_down_the_first_column_and_remembered() {
    let mut setup = one_output(&["Docs/", "a.txt", "b.txt"]);
    setup.wait("the files to be placed", |setup| {
        setup.cell("b.txt").is_some()
    });
    // Folders come first, then the names in order, down the first column.
    assert_eq!(setup.cell("Docs"), Some((0, 0)));
    assert_eq!(setup.cell("a.txt"), Some((0, 1)));
    assert_eq!(setup.cell("b.txt"), Some((0, 2)));
    let saved = std::fs::read_to_string(&setup.state).expect("saved");
    assert!(saved.contains("a.txt"), "{saved}");
}

#[test]
fn a_double_click_on_a_launcher_starts_it_through_the_helper_and_on_a_file_opens_it() {
    let mut setup = one_output(&["a.txt", "tool.desktop"]);
    setup.wait("the files to be placed", |setup| {
        setup.cell("tool.desktop").is_some()
    });
    // a.txt is the first tile and tool.desktop the second.
    let (x, y) = middle(0, 0);
    setup.click(x, y);
    setup.click(x, y);
    setup.wait("the file to open", |setup| {
        !setup.world.started.borrow().is_empty()
    });
    assert_eq!(
        setup.world.started.borrow()[0],
        [
            "xdg-open".to_owned(),
            format!("{}", setup.folder.path().join("a.txt").display())
        ]
    );
    let (x, y) = middle(0, 1);
    setup.click(x, y);
    setup.click(x, y);
    setup.wait("the launcher to start", |setup| {
        setup.world.started.borrow().len() >= 2
    });
    let command = setup.world.started.borrow()[1].clone();
    assert!(
        command.contains(&"--notify-errors".to_owned()),
        "{command:?}"
    );
    assert_eq!(
        command.last().map(String::as_str),
        Some(
            setup
                .folder
                .path()
                .join("tool.desktop")
                .to_str()
                .expect("utf-8")
        ),
        "the helper is given the launcher's path, the application's own entry is not installed"
    );
}

#[test]
fn dragging_a_file_to_another_cell_moves_it_and_the_place_is_kept() {
    let mut setup = one_output(&["a.txt"]);
    setup.wait("the file to be placed", |setup| {
        setup.cell("a.txt").is_some()
    });
    assert_eq!(setup.cell("a.txt"), Some((0, 0)));
    let (x, y) = middle(0, 0);
    setup.press_at(x, y, 0x110);
    for step in 1..=8 {
        let node = setup.surface();
        let at = (x + f64::from(step) * 52.0, y + f64::from(step) * 20.0);
        setup.rig.comp.pointer(node.0, "motion", at.0, at.1, 0);
        setup.rig.turn();
    }
    setup.release_at(x + 416.0, y + 160.0, 0x110);
    setup.wait("the file to move", |setup| {
        setup.cell("a.txt") != Some((0, 0))
    });
    // 416 px across is four cells of 104 and 160 px down is one cell of 124 (and a bit): the tile is dropped by its grab point.
    assert_eq!(setup.cell("a.txt"), Some((4, 1)));
    // A new run of the plugin over the same state file finds it there.
    let (store, problem) = Store::load(Some(setup.state.clone()));
    assert_eq!(problem, None);
    assert_eq!(store.cells("primary").get("a.txt"), Some(&(4, 1)));
}

#[test]
fn a_right_press_on_the_empty_desktop_asks_the_wallpaper_for_its_menu_where_it_was() {
    let mut setup = one_output(&["a.txt"]);
    setup.wait("the file to be placed", |setup| {
        setup.cell("a.txt").is_some()
    });
    setup.press_at(700.0, 400.0, 0x111);
    setup.release_at(700.0, 400.0, 0x111);
    setup.wait("the menu to be asked for", |setup| {
        !setup.world.menus.borrow().is_empty()
    });
    let at = setup.world.menus.borrow()[0].clone();
    assert_eq!(at.connector, "DP-1");
    assert!(
        (at.x - 700.0).abs() < 1.0 && (at.y - 400.0).abs() < 1.0,
        "{at:?}"
    );
}

#[test]
fn an_application_dropped_on_the_desktop_that_is_not_installed_writes_nothing_and_says_why() {
    let mut setup = one_output(&[]);
    setup.rig.turn();
    let result = setup.items.dropped(&Dropped {
        desktop_id: "no-such-application-here.desktop".to_owned(),
        x: 300.0,
        y: 300.0,
    });
    assert!(result.is_err());
    assert!(!folder_has(
        setup.folder.path(),
        "no-such-application-here.desktop"
    ));
    // A point that is on no desktop is refused as well.
    let outside = setup.items.dropped(&Dropped {
        desktop_id: "x.desktop".to_owned(),
        x: 5000.0,
        y: 5.0,
    });
    assert!(outside.is_err());
}

#[test]
fn an_existing_launcher_dropped_again_is_moved_to_the_cell_under_the_drop() {
    let mut setup = one_output(&["app.desktop"]);
    setup.wait("the launcher to be placed", |setup| {
        setup.cell("app.desktop").is_some()
    });
    let at = middle(5, 2);
    let path = setup
        .items
        .dropped(&Dropped {
            desktop_id: "app.desktop".to_owned(),
            x: at.0,
            y: at.1,
        })
        .expect("a launcher that is there already is kept");
    assert_eq!(path, setup.folder.path().join("app.desktop"));
    assert_eq!(setup.cell("app.desktop"), Some((5, 2)));
}

fn folder_has(folder: &Path, name: &str) -> bool {
    folder.join(name).exists()
}
