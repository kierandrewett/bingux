//! A StatusNotifierItem for the session tests of the bar's tray.
//!
//! `bingux-test-tray-item LOG [--no-icon]` owns `org.example.FakeTray` on the session bus, serves an item with a 22 px orange
//! pixmap and a dbusmenu (an entry, a separator, a ticked entry, and one with a sub entry), registers with the watcher once
//! the shell's tray serves it, and appends every call an item or menu receives to the file `LOG`, one line each: `Activate x,y`,
//! `SecondaryActivate x,y`, `ContextMenu x,y`, `Scroll delta orientation`, `Event id kind`. With `--no-icon` the item names no
//! icon, has no pixmap and calls itself Tailscale, as the one that draws a glyph of its own. With `BINGUX_TEST_TRAY_MENU_DELAY_MS`
//! set, `GetLayout` answers that many milliseconds late, as an application that builds its menu on demand does.

use std::collections::HashMap;
use std::io::Write as _;
use std::process::ExitCode;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bingux_system::Bus;
use bingux_system::testing::{Fake, array_of, dict_sv, object_path};
use zbus::wire::StructureBuilder;
use zbus::{OwnedVariant, Variant};

const NAME: &str = "org.example.FakeTray";
const ITEM: &str = "/StatusNotifierItem";
const ITEM_IFACE: &str = "org.kde.StatusNotifierItem";
const MENU: &str = "/MenuBar";
const MENU_IFACE: &str = "com.canonical.dbusmenu";
const WATCHER: &str = "org.kde.StatusNotifierWatcher";

/// The pixmap's side in pixels.
const SIDE: i32 = 22;

type Layout = (i32, HashMap<String, OwnedVariant>, Vec<OwnedVariant>);

fn owned(value: impl Into<Variant<'static>>) -> OwnedVariant {
    let value: Variant<'static> = value.into();
    value
        .try_to_owned()
        .expect("a value without file descriptors")
}

/// A menu entry as it sits among its parent's children: a variant holding the `(ia{sv}av)` structure.
fn entry(
    id: i32,
    properties: Vec<(&str, Variant<'static>)>,
    children: Vec<OwnedVariant>,
) -> OwnedVariant {
    let children = array_of(
        "v",
        children
            .into_iter()
            .map(|child| Variant::Variant(Box::new(Variant::from(child))))
            .collect(),
    );
    let structure = StructureBuilder::new()
        .add_field(id)
        .append_field(dict_sv(properties))
        .append_field(children)
        .build()
        .expect("a menu entry");
    owned(Variant::Structure(structure))
}

fn text(value: &str) -> Variant<'static> {
    Variant::from(value.to_owned())
}

/// The layout the menu answers `GetLayout` with.
fn layout() -> Layout {
    let sub = entry(5, vec![("label", text("Sub entry"))], vec![]);
    let children = vec![
        entry(1, vec![("label", text("Open Fake"))], vec![]),
        entry(2, vec![("type", text("separator"))], vec![]),
        entry(
            3,
            vec![
                ("label", text("Mute all")),
                ("toggle-type", text("checkmark")),
                ("toggle-state", Variant::from(1i32)),
            ],
            vec![],
        ),
        entry(
            4,
            vec![
                ("label", text("More")),
                ("children-display", text("submenu")),
            ],
            vec![sub],
        ),
    ];
    let root = std::iter::once(("children-display".to_owned(), owned(text("submenu")))).collect();
    (0, root, children)
}

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let Some(log) = args.next() else {
        eprintln!("usage: bingux-test-tray-item LOG [--no-icon]");
        return ExitCode::from(2);
    };
    let no_icon = args.next().as_deref() == Some("--no-icon");
    let Ok(bus) = Bus::session() else {
        eprintln!("no session bus");
        return ExitCode::FAILURE;
    };
    let fake = Fake::start(&bus, Some(NAME));
    let log = Arc::new(Mutex::new(
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log)
            .expect("the log file"),
    ));
    let note = move |line: String| {
        let _ = writeln!(log.lock().expect("the log"), "{line}");
    };

    let (id, title) = if no_icon {
        ("systray_1", "Tailscale")
    } else {
        ("fake-tray", "Fake Tray")
    };
    fake.set(ITEM, ITEM_IFACE, "Id", id.to_owned());
    fake.set(ITEM, ITEM_IFACE, "Title", title.to_owned());
    fake.set(ITEM, ITEM_IFACE, "Category", "ApplicationStatus".to_owned());
    fake.set(ITEM, ITEM_IFACE, "Status", "Active".to_owned());
    let pixels: Vec<u8> = (0..SIDE * SIDE)
        .flat_map(|_| [0xff, 0xff, 0x7a, 0x00])
        .collect();
    let pixmap = Variant::Structure(
        StructureBuilder::new()
            .add_field(SIDE)
            .add_field(SIDE)
            .add_field(pixels)
            .build()
            .expect("a pixmap"),
    );
    if !no_icon {
        fake.set(
            ITEM,
            ITEM_IFACE,
            "IconPixmap",
            array_of("(iiay)", vec![pixmap]),
        );
    }
    fake.set(ITEM, ITEM_IFACE, "ItemIsMenu", false);
    fake.set(ITEM, ITEM_IFACE, "Menu", object_path(MENU));
    for member in ["Activate", "SecondaryActivate", "ContextMenu"] {
        let note = note.clone();
        fake.method(ITEM_IFACE, member, move |_, _, (x, y): (i32, i32)| {
            note(format!("{member} {x},{y}"));
            Ok(())
        });
    }
    {
        let note = note.clone();
        fake.method(
            ITEM_IFACE,
            "Scroll",
            move |_, _, (delta, orientation): (i32, String)| {
                note(format!("Scroll {delta} {orientation}"));
                Ok(())
            },
        );
    }
    fake.set(MENU, MENU_IFACE, "Version", 3u32);
    fake.method(MENU_IFACE, "AboutToShow", |_, _, (id,): (i32,)| Ok(id == 4));
    let delay = std::env::var("BINGUX_TEST_TRAY_MENU_DELAY_MS")
        .ok()
        .and_then(|text| text.parse::<u64>().ok())
        .map_or(Duration::ZERO, Duration::from_millis);
    fake.method(
        MENU_IFACE,
        "GetLayout",
        move |_, _, (_parent, _depth, _names): (i32, i32, Vec<String>)| {
            std::thread::sleep(delay);
            Ok((7u32, layout()))
        },
    );
    fake.method(
        MENU_IFACE,
        "Event",
        move |_, _, (id, kind, _data, _time): (i32, String, OwnedVariant, u32)| {
            note(format!("Event {id} {kind}"));
            Ok(())
        },
    );

    // The shell's tray serves the watcher when it starts: register as soon as it does, and again if it restarts.
    let mut registered = false;
    loop {
        let served = bus.name_has_owner(WATCHER);
        if served && !registered {
            let done = bus.call_unit(
                WATCHER,
                "/StatusNotifierWatcher",
                WATCHER,
                "RegisterStatusNotifierItem",
                &(NAME,),
            );
            match &done {
                Ok(()) => eprintln!("registered with the watcher"),
                Err(error) => eprintln!("registering failed: {error}"),
            }
            registered = done.is_ok();
        } else if !served {
            registered = false;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}
