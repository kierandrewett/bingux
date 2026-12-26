//! The dock's model driven the way a person drives the dock, on a made-up clock: what each gesture asks the plugin to do and
//! what the frames show.

use std::time::{Duration, Instant};

use bingux_config::schema::{Desktop, DockApps, DockFolder};
use bingux_ui::desktop::{Body, Plate};
use bingux_ui::platform::apps::parse_entry;

use crate::apps::Apps;
use crate::config::Prefs;
use crate::dock::Dock;
use crate::effects::{Effect, Place, TooltipCard};
use crate::pointer::Button;
use crate::windows::{Act, Window, WindowId};

struct Rig {
    dock: Dock,
    now: Instant,
}

fn apps() -> Apps {
    let entry = |id: &str, name: &str| {
        parse_entry(
            id,
            &format!("[Desktop Entry]\nType=Application\nName={name}\nExec={name}\nIcon={id}\n"),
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

fn prefs(pinned: &[&str], folders: Vec<DockFolder>) -> Prefs {
    let desktop = Desktop {
        dock_apps: Some(DockApps {
            pinned_apps: pinned.iter().map(|id| (*id).to_owned()).collect(),
            order: pinned.iter().map(|id| (*id).to_owned()).collect(),
        }),
        dock_folders: folders,
        ..Desktop::default()
    };
    Prefs::from_desktop(&desktop)
}

fn window(id: u64, app_id: &str, focused: bool) -> Window {
    Window {
        id: WindowId(id),
        app_id: app_id.to_owned(),
        title: format!("{app_id} {id}"),
        focused,
        ..Window::default()
    }
}

impl Rig {
    fn new(pinned: &[&str], windows: Vec<Window>) -> Self {
        Self::with(prefs(pinned, Vec::new()), windows)
    }

    fn with(prefs: Prefs, windows: Vec<Window>) -> Self {
        let now = Instant::now();
        let output = Place {
            x: 0.0,
            y: 0.0,
            width: 1920.0,
            height: 1080.0,
        };
        let mut dock = Dock::new(output, prefs, false, now);
        dock.set_apps(apps(), now);
        dock.set_windows(windows, now);
        dock.show(now);
        let mut rig = Self { dock, now };
        rig.advance(1000);
        rig.dock.take_effects();
        rig
    }

    fn advance(&mut self, ms: u64) {
        let mut left = ms;
        while left > 0 {
            let step = left.min(10);
            self.now += Duration::from_millis(step);
            self.dock.tick(self.now);
            left -= step;
        }
    }

    fn effects(&mut self) -> Vec<Effect> {
        self.dock.take_effects()
    }

    /// The centre of tile `index`, in the surface's own pixels.
    fn centre(&self, index: usize) -> (f64, f64) {
        let view = self.dock.view(self.now);
        let tile = &view.tiles_in_order(&self.dock)[index];
        let x = f64::from(view.origin + tile.x + tile.slot / 2.0);
        (x, 44.0)
    }

    fn click(&mut self, index: usize, button: Button) {
        let (x, y) = self.centre(index);
        self.dock.pointer_move(x, y, self.now);
        self.dock.pointer_button(x, y, button, true, self.now);
        self.advance(20);
        self.dock.pointer_button(x, y, button, false, self.now);
    }
}

trait InOrder {
    fn tiles_in_order(&self, dock: &Dock) -> Vec<bingux_ui::desktop::Tile>;
}

impl InOrder for bingux_ui::desktop::DockStrip {
    fn tiles_in_order(&self, dock: &Dock) -> Vec<bingux_ui::desktop::Tile> {
        dock.groups()
            .iter()
            .filter_map(|group| self.tiles.iter().find(|tile| tile.id == group.id).cloned())
            .collect()
    }
}

fn ids(rig: &Rig) -> Vec<String> {
    rig.dock
        .groups()
        .iter()
        .map(|group| group.id.clone())
        .collect()
}

#[test]
fn five_tiles_make_a_surface_of_the_reference_size_at_the_middle() {
    let rig = Rig::new(
        &["files", "terminal", "editor"],
        vec![window(1, "browser", false)],
    );
    let view = rig.dock.view(rig.now);
    assert_eq!(view.tiles.len(), 4);
    // 4 tiles of 72, 3 gaps of 4, 12 between the sections, 16 of padding.
    assert_eq!(view.width, 4.0 * 72.0 + 3.0 * 4.0 + 12.0 + 16.0);
    let surface = rig.dock.surface_rect(rig.now);
    assert_eq!(surface.width, f64::from(view.width));
    assert_eq!(surface.x, ((1920.0 - surface.width) / 2.0));
    assert_eq!(surface.y + surface.height, 1080.0 - 8.0);
    assert!(view.divider.is_some());
}

#[test]
fn a_dock_with_nothing_in_it_is_not_there() {
    let rig = Rig::new(&[], Vec::new());
    assert!(!rig.dock.visible());
    assert_eq!(rig.dock.surface_rect(rig.now).width, 0.0);
}

#[test]
fn a_click_on_an_app_with_no_window_starts_it_and_tells_the_compositor() {
    let mut rig = Rig::new(&["files", "terminal"], Vec::new());
    rig.click(1, Button::Left);
    let effects = rig.effects();
    rig.advance(300);
    assert!(effects.contains(&Effect::Interacted));
    assert!(effects.contains(&Effect::BeginFeedback {
        group: "terminal".to_owned(),
        desktop_id: "terminal.desktop".to_owned()
    }));
    let launch = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Launch {
                group,
                desktop_id,
                new_window,
                ..
            } => Some((group.clone(), desktop_id.clone(), *new_window)),
            _ => None,
        })
        .expect("a launch");
    assert_eq!(
        launch,
        ("terminal".to_owned(), "terminal.desktop".to_owned(), false)
    );
    assert!(effects.contains(&Effect::LaunchGrowth {
        group: "terminal".to_owned()
    }));
    // The tile shows the loading pill while it waits.
    let view = rig.dock.view(rig.now);
    let tile = view
        .tiles
        .iter()
        .find(|tile| tile.id == "terminal")
        .expect("a tile");
    assert_eq!(tile.indicators.width, 28.0);
}

#[test]
fn a_new_window_ends_the_wait_and_a_missing_one_fails_the_launch_after_20_seconds() {
    let mut rig = Rig::new(&["files"], Vec::new());
    rig.click(0, Button::Left);
    rig.effects();
    rig.advance(19_000);
    assert!(
        !rig.effects()
            .iter()
            .any(|effect| matches!(effect, Effect::Notify(_)))
    );
    rig.advance(1_300);
    let notices: Vec<_> = rig
        .effects()
        .into_iter()
        .filter_map(|effect| match effect {
            Effect::Notify(notice) => Some(notice),
            _ => None,
        })
        .collect();
    assert_eq!(notices.len(), 1);
    assert_eq!(notices[0].name, "Files");
    assert!(
        notices[0]
            .message
            .starts_with("No new application window appeared")
    );
    let view = rig.dock.view(rig.now);
    let Body::App(app) = &view.tiles[0].body else {
        panic!("an app");
    };
    assert!(app.faded, "the failure fades the icon");
    assert_eq!(
        rig.dock.tooltip_text(&rig.dock.groups()[0].clone()),
        "Files - Could not open; click to retry"
    );
}

#[test]
fn a_click_on_the_focused_app_minimises_it_and_the_next_brings_it_back() {
    let mut rig = Rig::new(
        &["files"],
        vec![window(1, "files", true), window(2, "files", false)],
    );
    rig.click(0, Button::Left);
    assert_eq!(
        rig.effects()
            .into_iter()
            .filter_map(|effect| match effect {
                Effect::Window(act) => Some(act),
                _ => None,
            })
            .collect::<Vec<_>>(),
        [
            Act::Minimise(WindowId(2), true),
            Act::Minimise(WindowId(1), true)
        ]
    );
    let mut first = window(1, "files", false);
    first.minimised = true;
    let mut second = window(2, "files", false);
    second.minimised = true;
    rig.dock.set_windows(vec![first, second], rig.now);
    rig.advance(50);
    rig.click(0, Button::Left);
    let acts: Vec<Act> = rig
        .effects()
        .into_iter()
        .filter_map(|effect| match effect {
            Effect::Window(act) => Some(act),
            _ => None,
        })
        .collect();
    assert_eq!(
        acts,
        [
            Act::Minimise(WindowId(1), false),
            Act::Activate(WindowId(1))
        ]
    );
}

#[test]
fn a_minimised_window_is_never_the_one_in_front_even_while_it_still_has_the_keyboard() {
    let mut rig = Rig::new(&["files"], vec![window(1, "files", true)]);
    let before = rig.dock.view(rig.now);
    assert_eq!(before.tiles[0].plate, Plate::Active);
    let dots = &before.tiles[0].indicators;
    assert_eq!(dots.dots.len(), 1);
    // The focused window is a wide accent pill: 16 wide, the accent all the way, in a strip 18 + 10 wide.
    assert_eq!((dots.dots[0].width, dots.dots[0].mix), (16.0, 1.0));
    assert_eq!(dots.width, 28.0);

    // A window whose flag was written alone is minimised and still holds the keyboard.
    let mut hidden = window(1, "files", true);
    hidden.minimised = true;
    rig.dock.set_windows(vec![hidden.clone()], rig.now);
    rig.advance(400);
    let after = rig.dock.view(rig.now);
    assert_eq!(after.tiles[0].plate, Plate::Clear);
    let dots = &after.tiles[0].indicators;
    // It keeps its dot, one window is one dot, but the dot is a narrow muted one and the strip has no pill's room.
    assert_eq!(dots.dots.len(), 1);
    assert_eq!((dots.dots[0].width, dots.dots[0].mix), (6.0, 0.0));
    assert_eq!(dots.width, 18.0);
    assert_eq!(dots.label, "1 windows");

    // Brought back, it is in front again.
    hidden.minimised = false;
    rig.dock.set_windows(vec![hidden], rig.now);
    rig.advance(400);
    let back = rig.dock.view(rig.now);
    assert_eq!(back.tiles[0].plate, Plate::Active);
    assert_eq!(
        (
            back.tiles[0].indicators.dots[0].width,
            back.tiles[0].indicators.dots[0].mix
        ),
        (16.0, 1.0)
    );
}

#[test]
fn when_the_keyboard_moves_on_from_a_minimised_window_its_dot_goes_narrow_and_the_other_dot_lights()
{
    let mut rig = Rig::new(
        &["files"],
        vec![window(1, "files", true), window(2, "files", false)],
    );
    // The compositor hands the keyboard to the next window when the focused one is minimised: the dots follow it.
    let first = {
        let mut window = window(1, "files", false);
        window.minimised = true;
        window
    };
    rig.dock
        .set_windows(vec![first, window(2, "files", true)], rig.now);
    rig.advance(400);
    let dots = &rig.dock.view(rig.now).tiles[0].indicators.dots;
    assert_eq!(dots.len(), 2);
    assert_eq!((dots[0].width, dots[0].mix), (6.0, 0.0));
    assert_eq!((dots[1].width, dots[1].mix), (16.0, 1.0));
}

#[test]
fn the_tile_export_gives_the_icon_of_the_tile_that_holds_a_window_and_refuses_a_window_with_none() {
    let rig = Rig::new(&["files", "terminal"], vec![window(1, "terminal", true)]);
    let icon = rig.dock.icon_size();
    let terminal = rig.dock.control_tile(WindowId(1), rig.now);
    assert_eq!(terminal["ok"], true);
    assert_eq!(
        (terminal["width"].as_f64(), terminal["height"].as_f64()),
        (Some(icon), Some(icon))
    );
    // The icon is the tile's place less its 8 px of padding, in global pixels: inside the dock's surface, on the output's bottom row.
    let groups = rig.dock.groups().to_vec();
    let id_of = |window: u64| {
        groups
            .iter()
            .find(|group| group.windows.contains(&WindowId(window)))
            .map(|group| group.id.clone())
    };
    let terminal_id = id_of(1).expect("a group holds the window");
    let tile = rig
        .dock
        .tile_place(&terminal_id, rig.now)
        .expect("the tile");
    assert_eq!(terminal["x"].as_f64(), Some(tile.x + 8.0));
    assert_eq!(terminal["y"].as_f64(), Some(tile.y + 8.0));
    let surface = rig.dock.surface_rect(rig.now);
    let y = terminal["y"].as_f64().expect("y");
    assert!(y > surface.y && y + icon < surface.y + surface.height);
    // The second pinned tile is to the right of the first.
    let files = groups
        .iter()
        .find(|group| group.id != terminal_id)
        .expect("the other pinned tile");
    let files = rig.dock.tile_place(&files.id, rig.now).expect("the tile");
    assert!(tile.x > files.x);
    let none = rig.dock.control_tile(WindowId(9), rig.now);
    assert_eq!(none["ok"], false);
}

#[test]
fn the_middle_button_opens_a_new_window_and_the_plate_follows_the_pointer_and_the_focus() {
    let mut rig = Rig::new(&["files", "terminal"], vec![window(1, "terminal", true)]);
    let view = rig.dock.view(rig.now);
    assert_eq!(view.tiles[0].plate, Plate::Clear);
    assert_eq!(view.tiles[1].plate, Plate::Active);
    let (x, y) = rig.centre(0);
    rig.dock.pointer_move(x, y, rig.now);
    assert_eq!(rig.dock.view(rig.now).tiles[0].plate, Plate::Hover);
    rig.dock.pointer_button(x, y, Button::Left, true, rig.now);
    assert_eq!(rig.dock.view(rig.now).tiles[0].plate, Plate::Pressed);
    rig.dock.pointer_button(x, y, Button::Left, false, rig.now);
    rig.effects();
    rig.click(0, Button::Middle);
    assert!(rig.effects().iter().any(|effect| matches!(
        effect,
        Effect::Launch {
            new_window: true,
            ..
        }
    )));
}

#[test]
fn a_tooltip_shows_after_500_ms_on_a_tile_and_goes_when_the_pointer_leaves() {
    let mut rig = Rig::new(&["files", "terminal"], Vec::new());
    let (x, y) = rig.centre(1);
    rig.dock.pointer_move(x, y, rig.now);
    rig.advance(490);
    assert!(rig.effects().is_empty());
    rig.advance(20);
    let effects = rig.effects();
    let Some(Effect::Tooltip(TooltipCard::Show { text, tile })) = effects.first() else {
        panic!("a tooltip: {effects:?}");
    };
    assert_eq!(text, "Terminal");
    assert_eq!(tile.width, 72.0);
    rig.dock.pointer_leave(rig.now);
    rig.advance(130);
    assert_eq!(rig.effects(), [Effect::Tooltip(TooltipCard::Hide)]);
}

#[test]
fn a_right_click_opens_the_apps_menu_over_its_tile_after_a_moment() {
    let mut rig = Rig::new(&["files", "terminal"], Vec::new());
    rig.click(1, Button::Right);
    assert!(
        !rig.effects()
            .iter()
            .any(|effect| matches!(effect, Effect::AppMenu { .. }))
    );
    rig.advance(40);
    let effects = rig.effects();
    let menu = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::AppMenu { group, tile } => Some((group.clone(), *tile)),
            _ => None,
        })
        .expect("a menu");
    assert_eq!(menu.0, "terminal");
    assert_eq!(menu.1.width, 72.0);
    let surface = rig.dock.surface_rect(rig.now);
    assert!(
        (menu.1.y - surface.y).abs() < 1.0,
        "the menu hangs from the surface's top ({}), not the tile's, which is {} lower: {}",
        surface.y,
        rig.dock.metrics().item_padding(),
        menu.1.y
    );
    // The tile stays lit while its menu is open, and a second right click closes it.
    assert_eq!(rig.dock.view(rig.now).tiles[1].plate, Plate::Hover);
    rig.click(1, Button::Right);
    assert!(rig.effects().contains(&Effect::CloseAppMenu));
}

#[test]
fn dragging_a_tile_along_the_row_makes_room_and_saves_the_new_order() {
    let mut rig = Rig::new(&["files", "terminal", "editor"], Vec::new());
    let (x, y) = rig.centre(0);
    rig.dock.pointer_move(x, y, rig.now);
    rig.dock.pointer_button(x, y, Button::Left, true, rig.now);
    // Under the threshold nothing is dragged.
    rig.dock.pointer_move(x + 5.0, y, rig.now);
    assert!(!rig.effects().contains(&Effect::GrabPointer(true)));
    // 160 px along: the nearest slot is the third (at 152).
    rig.dock.pointer_move(x + 160.0, y, rig.now);
    assert!(rig.effects().contains(&Effect::GrabPointer(true)));
    rig.advance(200);
    let view = rig.dock.view(rig.now);
    let moved = view
        .tiles
        .iter()
        .find(|tile| tile.id == "files")
        .expect("the dragged tile");
    assert_eq!(moved.scale, 1.06);
    assert_eq!(moved.shift, 160.0);
    let terminal = view
        .tiles
        .iter()
        .find(|tile| tile.id == "terminal")
        .expect("a tile");
    assert_eq!(terminal.shift, -76.0, "the second tile makes room");
    assert_eq!(terminal.opacity, 0.65, "the others dim");
    rig.dock
        .pointer_button(x + 160.0, y, Button::Left, false, rig.now);
    // It settles over 180 ms, then the order is saved.
    rig.advance(100);
    assert!(
        rig.effects()
            .iter()
            .all(|effect| !matches!(effect, Effect::Save { .. }))
    );
    rig.advance(120);
    let effects = rig.effects();
    let saved = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Save { layout, .. } => Some(layout.clone()),
            _ => None,
        })
        .expect("a save");
    assert_eq!(saved.order, ["terminal", "editor", "files"]);
    assert!(effects.contains(&Effect::GrabPointer(false)));
    assert_eq!(ids(&rig), ["terminal", "editor", "files"]);
}

#[test]
fn a_drag_cancelled_by_a_press_without_movement_is_a_click() {
    let mut rig = Rig::new(&["files"], Vec::new());
    rig.click(0, Button::Left);
    assert!(
        rig.effects()
            .iter()
            .any(|effect| matches!(effect, Effect::Launch { .. }))
    );
}

#[test]
fn resting_a_dragged_app_on_another_for_420_ms_and_releasing_makes_a_folder() {
    let mut rig = Rig::new(&["files", "terminal", "editor"], Vec::new());
    let (x, y) = rig.centre(0);
    let (target, _) = rig.centre(1);
    rig.dock.pointer_move(x, y, rig.now);
    rig.dock.pointer_button(x, y, Button::Left, true, rig.now);
    rig.dock.pointer_move(x + 20.0, y, rig.now);
    rig.dock.pointer_move(target, y, rig.now);
    let ring = rig
        .dock
        .view(rig.now)
        .tiles
        .iter()
        .find(|tile| tile.id == "terminal")
        .expect("a tile")
        .ring;
    assert!(ring > 0.0, "the app under the pointer has the ring");
    // Released before the 420 ms is up, the app only moves; it is the wait that makes the folder.
    rig.advance(450);
    rig.dock
        .pointer_button(target, y, Button::Left, false, rig.now);
    rig.advance(300);
    let saved = rig
        .effects()
        .into_iter()
        .find_map(|effect| match effect {
            Effect::Save { layout, .. } => Some(layout),
            _ => None,
        })
        .expect("a folder is saved");
    assert_eq!(saved.folders.len(), 1);
    assert_eq!(saved.folders[0].apps, ["terminal", "files"]);
    assert_eq!(saved.folders[0].name, "Folder");
    assert_eq!(
        saved.order,
        [saved.folders[0].id.clone(), "editor".to_owned()]
    );
}

#[test]
fn the_wheel_over_an_app_cycles_its_windows_one_turn_in_140_ms() {
    let mut rig = Rig::new(
        &["files"],
        vec![window(1, "files", true), window(2, "files", false)],
    );
    let (x, y) = rig.centre(0);
    rig.dock.pointer_move(x, y, rig.now);
    rig.dock.wheel(x, y, 0.0, 15.0, rig.now);
    let acts: Vec<Act> = rig
        .effects()
        .into_iter()
        .filter_map(|effect| match effect {
            Effect::Window(act) => Some(act),
            _ => None,
        })
        .collect();
    assert_eq!(
        acts,
        [
            Act::Minimise(WindowId(2), false),
            Act::Activate(WindowId(2))
        ]
    );
    // Another turn straight away is ignored.
    rig.dock
        .wheel(x, y, 0.0, 15.0, rig.now + Duration::from_millis(50));
    assert!(rig.effects().is_empty());
}

#[test]
fn a_new_app_enters_over_360_ms_and_a_closed_one_leaves_in_its_slot_then_goes() {
    let mut rig = Rig::new(&["files"], vec![window(1, "browser", false)]);
    rig.dock.set_windows(
        vec![window(1, "browser", false), window(2, "editor", false)],
        rig.now,
    );
    rig.advance(20);
    let view = rig.dock.view(rig.now);
    let entering = view
        .tiles
        .iter()
        .find(|tile| tile.id == "editor")
        .expect("a tile");
    assert!(entering.slot < 72.0, "its slot is still opening");
    assert!(entering.slide != 0.0);
    rig.advance(400);
    let entering = rig
        .dock
        .view(rig.now)
        .tiles
        .into_iter()
        .find(|tile| tile.id == "editor")
        .expect("a tile");
    assert_eq!(entering.slot, 72.0);
    assert_eq!(entering.slide, 0.0);
    rig.dock
        .set_windows(vec![window(2, "editor", false)], rig.now);
    rig.advance(20);
    assert_eq!(
        ids(&rig),
        ["files", "browser", "editor"].map(str::to_owned),
        "it keeps its slot while it leaves"
    );
    rig.advance(500);
    assert_eq!(ids(&rig), ["files", "editor"]);
}

#[test]
fn an_unpinned_app_pins_by_the_menu_and_unpins_again() {
    let mut rig = Rig::new(&[], vec![window(1, "browser", false)]);
    rig.dock.set_pinned("browser", true, rig.now);
    let saved = rig
        .effects()
        .into_iter()
        .find_map(|effect| match effect {
            Effect::Save { layout, .. } => Some(layout),
            _ => None,
        })
        .expect("a save");
    assert_eq!(saved.pinned, ["browser"]);
    rig.dock.set_pinned("browser", false, rig.now);
    let saved = rig
        .effects()
        .into_iter()
        .find_map(|effect| match effect {
            Effect::Save { layout, .. } => Some(layout),
            _ => None,
        })
        .expect("a save");
    assert!(saved.pinned.is_empty());
}

#[test]
fn a_folder_is_one_tile_of_the_colour_and_name_it_was_saved_with() {
    let folder = DockFolder {
        id: "folder:1".into(),
        name: "Work".into(),
        color: "red".into(),
        apps: vec!["files".into(), "terminal".into(), "editor".into()],
    };
    let mut prefs = prefs(&["files", "terminal", "editor", "browser"], vec![folder]);
    prefs.layout.order = vec!["folder:1".into(), "browser".into()];
    let rig = Rig::with(prefs, Vec::new());
    assert_eq!(ids(&rig), ["folder:1", "browser"]);
    let view = rig.dock.view(rig.now);
    let Body::Folder(folder) = &view.tiles[0].body else {
        panic!("a folder");
    };
    assert_eq!(folder.color, "red");
    assert_eq!(folder.minis.len(), 3);
    assert_eq!(folder.columns, 2);
    assert_eq!(rig.dock.tooltip_text(&rig.dock.groups()[0].clone()), "Work");
}

fn launches(effects: &[Effect]) -> Vec<(String, String, bool)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Launch {
                group,
                desktop_id,
                new_window,
                ..
            } => Some((group.clone(), desktop_id.clone(), *new_window)),
            _ => None,
        })
        .collect()
}

#[test]
fn a_script_lists_the_tiles_with_their_place_pin_and_windows() {
    let rig = Rig::new(
        &["files", "terminal"],
        vec![window(1, "browser", false), window(2, "browser", false)],
    );
    let list = rig.dock.control_list();
    let apps = list["apps"].as_array().expect("a list");
    assert_eq!(apps.len(), 3);
    assert_eq!(apps[0]["id"], "files");
    assert_eq!(apps[0]["name"], "Files");
    assert_eq!(apps[0]["index"], 0);
    assert_eq!(apps[0]["pinned"], true);
    assert_eq!(apps[0]["windows"], 0);
    assert_eq!(apps[2]["id"], "browser");
    assert_eq!(apps[2]["pinned"], false);
    assert_eq!(apps[2]["windows"], 2);
}

#[test]
fn a_script_pins_and_unpins_a_tile_as_the_menu_does() {
    let mut rig = Rig::new(&["files"], vec![window(1, "browser", false)]);
    assert_eq!(
        rig.dock.control_pin("browser", true, rig.now),
        Ok(json_ok())
    );
    let saved = rig
        .effects()
        .into_iter()
        .find_map(|effect| match effect {
            Effect::Save { layout, .. } => Some(layout),
            _ => None,
        })
        .expect("a save");
    assert_eq!(saved.pinned, ["files", "browser"]);
    assert_eq!(
        rig.dock.control_pin("browser", false, rig.now),
        Ok(json_ok())
    );
    assert_eq!(
        rig.dock.control_pin("nothing", true, rig.now),
        Err("Dock item no longer exists".to_owned())
    );
}

fn json_ok() -> serde_json::Value {
    serde_json::json!({ "ok": true })
}

#[test]
fn a_script_moves_a_tile_within_its_section_only() {
    let mut rig = Rig::new(
        &["files", "terminal", "editor"],
        vec![window(1, "browser", false)],
    );
    assert_eq!(rig.dock.control_move("files", 2, rig.now), Ok(json_ok()));
    let saved = rig
        .effects()
        .into_iter()
        .find_map(|effect| match effect {
            Effect::Save { layout, .. } => Some(layout),
            _ => None,
        })
        .expect("a save");
    assert_eq!(&saved.order[..3], ["terminal", "editor", "files"]);
    assert_eq!(
        rig.dock.control_move("files", 3, rig.now),
        Err("Pin or unpin the app before moving it across dock sections".to_owned())
    );
    assert_eq!(
        rig.dock.control_move("files", 9, rig.now),
        Err("Invalid dock position".to_owned())
    );
}

#[test]
fn a_script_launches_and_activates_a_tile() {
    let mut rig = Rig::new(&["files", "terminal"], vec![window(1, "terminal", false)]);
    assert_eq!(rig.dock.control_launch("files", rig.now), Ok(json_ok()));
    assert_eq!(
        launches(&rig.effects()),
        [("files".to_owned(), "files.desktop".to_owned(), true)]
    );
    // No window: activating starts it, without asking for a new window.
    rig.advance(300);
    assert_eq!(rig.dock.control_activate("files", rig.now), Ok(json_ok()));
    assert_eq!(
        launches(&rig.effects()),
        [("files".to_owned(), "files.desktop".to_owned(), false)]
    );
    // A window: it is brought back and raised.
    assert_eq!(
        rig.dock.control_activate("terminal", rig.now),
        Ok(json_ok())
    );
    let effects = rig.effects();
    assert!(effects.contains(&Effect::Window(Act::Minimise(WindowId(1), false))));
    assert!(effects.contains(&Effect::Window(Act::Activate(WindowId(1)))));
    assert!(launches(&effects).is_empty());
}

#[test]
fn a_script_starts_an_installed_app_the_dock_does_not_show() {
    let mut rig = Rig::new(&["files"], Vec::new());
    assert_eq!(
        rig.dock.control_launch_app("editor.desktop", true, rig.now),
        Ok(serde_json::json!({ "ok": true, "pending": true, "id": "editor.desktop" }))
    );
    let effects = rig.effects();
    assert_eq!(
        launches(&effects),
        [("editor".to_owned(), "editor.desktop".to_owned(), true)]
    );
    assert!(effects.contains(&Effect::BeginFeedback {
        group: "editor".to_owned(),
        desktop_id: "editor.desktop".to_owned()
    }));
    assert_eq!(
        rig.dock.control_launch_app("missing", false, rig.now),
        Err("Installed application not found; use apps list".to_owned())
    );
}

#[test]
fn a_script_lists_the_windows_the_dock_follows_with_their_state() {
    let mut minimised = window(2, "terminal", false);
    minimised.minimised = true;
    let mut dialog = window(3, "terminal", false);
    dialog.child = true;
    let rig = Rig::new(
        &["terminal"],
        vec![window(1, "terminal", true), minimised, dialog],
    );
    let list = rig.dock.control_windows();
    let windows = list["windows"].as_array().expect("a list");
    assert_eq!(windows.len(), 2, "a dialog is not a window of the list");
    assert_eq!(windows[0]["id"], "1");
    assert_eq!(windows[0]["appId"], "terminal");
    assert_eq!(windows[0]["active"], true);
    assert_eq!(windows[0]["minimized"], false);
    assert_eq!(windows[1]["id"], "2");
    assert_eq!(windows[1]["minimized"], true);
}

#[test]
fn a_script_reads_the_layout_the_dock_holds() {
    let rig = Rig::new(&["files", "terminal"], vec![window(1, "browser", false)]);
    let layout = rig.dock.control_layout();
    assert_eq!(layout["ready"], true);
    assert_eq!(
        layout["pinnedApps"],
        serde_json::json!(["files", "terminal"])
    );
    let applications = layout["applications"].as_array().expect("a list");
    assert_eq!(
        applications.len(),
        2,
        "the browser is open but not pinned, so it is not in the layout"
    );
    assert_eq!(applications[0]["id"], "files");
}
