//! The tray against a fake application with a StatusNotifierItem and a
//! dbusmenu, on a private bus.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bingux_sni::{Bus, Category, ErrorKind, Item, MenuEvent, Orientation, Status, Toggle, Tray};
use bingux_system::testing::{Fake, PrivateBus, array_of, eventually, object_path};
use zbus::wire::StructureBuilder;
use zbus::{OwnedVariant, Variant};

const APP: &str = "org.example.App";
const ITEM: &str = "/StatusNotifierItem";
const ITEM_IFACE: &str = "org.kde.StatusNotifierItem";
const MENU: &str = "/MenuBar";
const MENU_IFACE: &str = "com.canonical.dbusmenu";
const WATCHER: &str = "org.kde.StatusNotifierWatcher";

type Layout = (i32, HashMap<String, OwnedVariant>, Vec<OwnedVariant>);

fn owned(value: impl Into<Variant<'static>>) -> OwnedVariant {
    let value: Variant<'static> = value.into();
    value.try_to_owned().unwrap()
}

fn props(entries: Vec<(&str, Variant<'static>)>) -> HashMap<String, OwnedVariant> {
    entries
        .into_iter()
        .map(|(k, v)| (k.to_string(), owned(v)))
        .collect()
}

/// A menu entry as it sits among its parent's children: a variant holding
/// the `(ia{sv}av)` structure.
fn child(id: i32, entries: Vec<(&str, Variant<'static>)>, kids: Vec<OwnedVariant>) -> OwnedVariant {
    let dict = bingux_system::testing::dict_sv(entries);
    let kids = array_of(
        "v",
        kids.into_iter()
            .map(|kid| Variant::Variant(Box::new(Variant::from(kid))))
            .collect(),
    );
    let structure = StructureBuilder::new()
        .add_field(id)
        .append_field(dict)
        .append_field(kids)
        .build()
        .unwrap();
    owned(Variant::Structure(structure))
}

fn pixmap(width: i32, height: i32, bytes: Vec<u8>) -> Variant<'static> {
    Variant::Structure(
        StructureBuilder::new()
            .add_field(width)
            .add_field(height)
            .add_field(bytes)
            .build()
            .unwrap(),
    )
}

struct App {
    bus: Bus,
    fake: Fake,
    calls: Arc<Mutex<Vec<String>>>,
}

fn app(private: &PrivateBus) -> App {
    let bus = private.bus();
    let fake = Fake::start(&bus, Some(APP));
    let calls = Arc::new(Mutex::new(Vec::new()));
    fake.set(ITEM, ITEM_IFACE, "Id", "example".to_string());
    fake.set(ITEM, ITEM_IFACE, "Title", "Example".to_string());
    fake.set(
        ITEM,
        ITEM_IFACE,
        "Category",
        "ApplicationStatus".to_string(),
    );
    fake.set(ITEM, ITEM_IFACE, "Status", "Active".to_string());
    fake.set(ITEM, ITEM_IFACE, "IconName", "example-symbolic".to_string());
    fake.set(
        ITEM,
        ITEM_IFACE,
        "IconThemePath",
        "/opt/example/icons".to_string(),
    );
    fake.set(
        ITEM,
        ITEM_IFACE,
        "IconPixmap",
        array_of(
            "(iiay)",
            vec![
                pixmap(2, 1, vec![255, 255, 0, 0, 128, 0, 255, 0]),
                // Too few bytes for its size: dropped.
                pixmap(4, 4, vec![0, 0, 0, 0]),
            ],
        ),
    );
    fake.set(
        ITEM,
        ITEM_IFACE,
        "AttentionIconName",
        "example-alert".to_string(),
    );
    fake.set(
        ITEM,
        ITEM_IFACE,
        "ToolTip",
        Variant::Structure(
            StructureBuilder::new()
                .add_field("example-tip".to_string())
                .append_field(array_of("(iiay)", vec![]))
                .add_field("Example is running".to_string())
                .add_field("3 unread".to_string())
                .build()
                .unwrap(),
        ),
    );
    fake.set(ITEM, ITEM_IFACE, "ItemIsMenu", false);
    fake.set(ITEM, ITEM_IFACE, "Menu", object_path(MENU));
    for member in ["Activate", "SecondaryActivate", "ContextMenu"] {
        let calls = calls.clone();
        fake.method(ITEM_IFACE, member, move |_, _, (x, y): (i32, i32)| {
            calls.lock().unwrap().push(format!("{member} {x},{y}"));
            Ok(())
        });
    }
    {
        let calls = calls.clone();
        fake.method(
            ITEM_IFACE,
            "Scroll",
            move |_, _, (delta, orientation): (i32, String)| {
                calls
                    .lock()
                    .unwrap()
                    .push(format!("Scroll {delta} {orientation}"));
                Ok(())
            },
        );
    }
    // The menu.
    fake.set(MENU, MENU_IFACE, "Version", 3u32);
    fake.method(MENU_IFACE, "AboutToShow", |_, _, (id,): (i32,)| Ok(id == 4));
    fake.method(
        MENU_IFACE,
        "GetLayout",
        |_, _, (parent, depth, names): (i32, i32, Vec<String>)| {
            assert_eq!((parent, depth, names.len()), (0, -1, 0));
            let sub = child(
                5,
                vec![("label", Variant::from("Sub entry".to_string()))],
                vec![],
            );
            let kids = vec![
                child(
                    1,
                    vec![
                        ("label", Variant::from("_Open".to_string())),
                        ("icon-name", Variant::from("document-open".to_string())),
                        (
                            "shortcuts",
                            array_of(
                                "as",
                                vec![Variant::from(vec!["Control".to_string(), "O".to_string()])],
                            ),
                        ),
                    ],
                    vec![],
                ),
                child(
                    2,
                    vec![("type", Variant::from("separator".to_string()))],
                    vec![],
                ),
                child(
                    3,
                    vec![
                        ("label", Variant::from("Mute__all".to_string())),
                        ("toggle-type", Variant::from("checkmark".to_string())),
                        ("toggle-state", Variant::from(1i32)),
                        ("enabled", Variant::from(false)),
                    ],
                    vec![],
                ),
                child(
                    4,
                    vec![
                        ("label", Variant::from("More".to_string())),
                        ("children-display", Variant::from("submenu".to_string())),
                    ],
                    vec![sub],
                ),
            ];
            let root: Layout = (
                0,
                props(vec![(
                    "children-display",
                    Variant::from("submenu".to_string()),
                )]),
                kids,
            );
            Ok((7u32, root))
        },
    );
    {
        let calls = calls.clone();
        fake.method(
            MENU_IFACE,
            "Event",
            move |_, _, (id, event, _data, _time): (i32, String, OwnedVariant, u32)| {
                calls.lock().unwrap().push(format!("Event {id} {event}"));
                Ok(())
            },
        );
    }
    App { bus, fake, calls }
}

fn register(bus: &Bus, name: &str) {
    bus.call_unit(
        WATCHER,
        "/StatusNotifierWatcher",
        WATCHER,
        "RegisterStatusNotifierItem",
        &(name,),
    )
    .unwrap();
}

fn start(private: &PrivateBus) -> Tray {
    Tray::start(private.bus()).unwrap()
}

fn first(tray: &Tray) -> Item {
    tray.items().unwrap().into_iter().next().expect("an item")
}

#[test]
fn a_registered_item_is_read_as_plain_data() {
    let private = PrivateBus::start();
    let tray = start(&private);
    let app = app(&private);
    assert!(tray.items().unwrap().is_empty());
    register(&app.bus, APP);
    let item = first(&tray);
    assert_eq!(item.key, format!("{APP}/StatusNotifierItem"));
    assert_eq!(
        (item.id.as_str(), item.title.as_str()),
        ("example", "Example")
    );
    assert_eq!(item.category, Category::ApplicationStatus);
    assert_eq!(item.status, Status::Active);
    assert_eq!(item.icon_name, "example-symbolic");
    assert_eq!(item.icon_theme_path, "/opt/example/icons");
    assert_eq!(
        item.icon_pixmaps.len(),
        1,
        "a pixmap of the wrong size is dropped"
    );
    assert_eq!(
        item.icon_pixmaps[0].to_rgba(),
        [255, 0, 0, 255, 0, 255, 0, 128]
    );
    assert_eq!(item.tooltip.title, "Example is running");
    assert_eq!(item.tooltip.description, "3 unread");
    assert_eq!(item.display_title(), "Example is running");
    assert!(!item.item_is_menu);
    assert_eq!(item.menu.as_deref(), Some(MENU));
}

#[test]
fn an_item_that_registers_a_path_is_found_at_its_unique_name() {
    let private = PrivateBus::start();
    let tray = start(&private);
    let app = app(&private);
    register(&app.bus, ITEM);
    let item = first(&tray);
    assert_eq!(item.key, format!("{}{ITEM}", app.fake.unique_name()));
    // Registering twice lists it once.
    register(&app.bus, ITEM);
    assert_eq!(tray.items().unwrap().len(), 1);
}

#[test]
fn the_attention_icon_shows_while_the_item_needs_attention() {
    let private = PrivateBus::start();
    let tray = start(&private);
    let app = app(&private);
    register(&app.bus, APP);
    assert_eq!(first(&tray).current_icon().0, "example-symbolic");
    app.fake
        .update(ITEM, ITEM_IFACE, "Status", "NeedsAttention".to_string());
    let item = first(&tray);
    assert_eq!(item.status, Status::NeedsAttention);
    assert_eq!(item.current_icon().0, "example-alert");
    app.fake
        .update(ITEM, ITEM_IFACE, "Status", "Passive".to_string());
    assert_eq!(first(&tray).status, Status::Passive);
}

#[test]
fn actions_reach_the_item() {
    let private = PrivateBus::start();
    let tray = start(&private);
    let app = app(&private);
    register(&app.bus, APP);
    let item = first(&tray);
    tray.activate(&item, 10, 20).unwrap();
    tray.secondary_activate(&item, 1, 2).unwrap();
    tray.context_menu(&item, 3, 4).unwrap();
    tray.scroll(&item, -1, Orientation::Vertical).unwrap();
    tray.scroll(&item, 2, Orientation::Horizontal).unwrap();
    assert_eq!(
        *app.calls.lock().unwrap(),
        [
            "Activate 10,20",
            "SecondaryActivate 1,2",
            "ContextMenu 3,4",
            "Scroll -1 vertical",
            "Scroll 2 horizontal"
        ]
    );
}

#[test]
fn the_menu_is_read_as_a_tree() {
    let private = PrivateBus::start();
    let tray = start(&private);
    let app = app(&private);
    register(&app.bus, APP);
    let item = first(&tray);
    let menu = tray.menu(&item).unwrap();
    assert_eq!(menu.revision, 7);
    assert_eq!(menu.root.id, 0);
    let entries = &menu.root.children;
    assert_eq!(entries.len(), 4);

    let open = &entries[0];
    assert_eq!(open.label, "_Open");
    assert_eq!(open.text(), "Open");
    assert_eq!(open.icon_name, "document-open");
    assert_eq!(open.shortcut, [["Control", "O"]]);
    assert!(open.enabled && open.visible && !open.separator);

    assert!(entries[1].separator);

    let mute = &entries[2];
    assert_eq!(mute.text(), "Mute_all");
    assert_eq!(mute.toggle, Toggle::Checkmark);
    assert!(mute.checked() && !mute.enabled);

    let more = &entries[3];
    assert!(more.submenu);
    assert_eq!(more.children.len(), 1);
    assert_eq!(more.children[0].text(), "Sub entry");
    assert_eq!(menu.find(5).map(|entry| entry.id), Some(5));
    assert!(menu.find(99).is_none());

    assert!(tray.about_to_show(&item, 4).unwrap());
    assert!(!tray.about_to_show(&item, 1).unwrap());
    tray.menu_event(&item, 1, MenuEvent::Clicked).unwrap();
    tray.menu_event(&item, 4, MenuEvent::Opened).unwrap();
    let calls = app.calls.lock().unwrap();
    assert!(calls.contains(&"Event 1 clicked".to_string()));
    assert!(calls.contains(&"Event 4 opened".to_string()));
}

#[test]
fn an_item_without_a_menu_has_none_to_read() {
    let private = PrivateBus::start();
    let tray = start(&private);
    let app = app(&private);
    app.fake.update(ITEM, ITEM_IFACE, "Menu", object_path("/"));
    register(&app.bus, APP);
    let item = first(&tray);
    assert_eq!(item.menu, None);
    assert_eq!(tray.menu(&item).unwrap_err().kind, ErrorKind::NotFound);
}

#[test]
fn the_watch_fires_for_new_items_new_icons_and_menu_changes() {
    let private = PrivateBus::start();
    let tray = start(&private);
    let app = app(&private);
    let watch = tray.watch().unwrap();
    assert!(!watch.wait(Duration::from_millis(100)));
    register(&app.bus, APP);
    assert!(watch.wait(Duration::from_secs(5)), "an item registered");
    app.fake.emit(ITEM, ITEM_IFACE, "NewIcon", &());
    assert!(watch.wait(Duration::from_secs(5)), "an icon changed");
    app.fake
        .emit(MENU, MENU_IFACE, "LayoutUpdated", &(8u32, 0i32));
    assert!(watch.wait(Duration::from_secs(5)), "the menu changed");
    app.fake
        .update(ITEM, ITEM_IFACE, "Title", "Renamed".to_string());
    assert!(watch.wait(Duration::from_secs(5)), "a property changed");
    assert_eq!(first(&tray).title, "Renamed");
}

#[test]
fn an_item_whose_application_goes_is_dropped() {
    let private = PrivateBus::start();
    let tray = start(&private);
    let app = app(&private);
    register(&app.bus, APP);
    assert_eq!(tray.items().unwrap().len(), 1);
    let watch = tray.watch().unwrap();
    while watch.changed() {}
    zbus::block_on(app.bus.connection().release_name(APP)).unwrap();
    eventually("the item to be dropped", || {
        tray.items().unwrap().is_empty()
    });
    assert!(watch.wait(Duration::from_secs(5)));
}

#[test]
fn a_second_tray_is_a_host_of_the_first_ones_watcher() {
    let private = PrivateBus::start();
    let first_tray = start(&private);
    let app = app(&private);
    register(&app.bus, APP);
    // Another process starts a host: the watcher name is taken, so it only
    // reads from the existing one.
    let second = start(&private);
    assert_eq!(second.items().unwrap().len(), 1);
    assert_eq!(first_tray.items().unwrap().len(), 1);
}
