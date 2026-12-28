//! A `com.canonical.dbusmenu` menu as a tree.

use std::collections::HashMap;

use bingux_system::{Bus, Error, Result};
use zbus::{OwnedVariant, Variant};

use crate::MENU_INTERFACE;
use crate::item::{Item, split_key};

/// A check mark or a radio button on an entry.
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub enum Toggle {
    None,
    Checkmark,
    Radio,
}

#[derive(Clone, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
pub struct MenuItem {
    /// The id to send events with. The root is 0.
    pub id: i32,
    /// The label with its mnemonic marker (`_`) still in it; see [`MenuItem::text`].
    pub label: String,
    pub enabled: bool,
    pub visible: bool,
    pub separator: bool,
    pub icon_name: String,
    /// A PNG, when the entry carries its icon as data.
    pub icon_data: Vec<u8>,
    pub toggle: Toggle,
    /// 0 off, 1 on, -1 not known.
    pub toggle_state: i32,
    /// Key chords such as `["Control", "Q"]`, any of which triggers the entry.
    pub shortcut: Vec<Vec<String>>,
    /// The entry opens a submenu, whether or not its children were sent.
    pub submenu: bool,
    pub children: Vec<MenuItem>,
}

impl MenuItem {
    /// The label without the mnemonic marker: a single `_` is dropped and
    /// `__` is a literal underscore.
    pub fn text(&self) -> String {
        let mut text = String::new();
        let mut chars = self.label.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '_' {
                if chars.peek() == Some(&'_') {
                    chars.next();
                    text.push('_');
                }
            } else {
                text.push(c);
            }
        }
        text
    }

    pub fn checked(&self) -> bool {
        self.toggle != Toggle::None && self.toggle_state == 1
    }
}

/// A whole menu: its revision and the root, whose children are the entries.
#[derive(Clone, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
pub struct Menu {
    pub revision: u32,
    pub root: MenuItem,
}

impl Menu {
    /// The entry with `id`, anywhere in the tree.
    pub fn find(&self, id: i32) -> Option<&MenuItem> {
        fn walk(item: &MenuItem, id: i32) -> Option<&MenuItem> {
            if item.id == id {
                return Some(item);
            }
            item.children.iter().find_map(|child| walk(child, id))
        }
        walk(&self.root, id)
    }
}

/// What happened to an entry.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MenuEvent {
    Clicked,
    Hovered,
    Opened,
    Closed,
}

impl MenuEvent {
    fn name(self) -> &'static str {
        match self {
            Self::Clicked => "clicked",
            Self::Hovered => "hovered",
            Self::Opened => "opened",
            Self::Closed => "closed",
        }
    }
}

type Layout = (i32, HashMap<String, OwnedVariant>, Vec<OwnedVariant>);

fn text(props: &HashMap<String, OwnedVariant>, key: &str) -> Option<String> {
    props
        .get(key)
        .and_then(|value| value.downcast_ref::<&str>().ok())
        .map(str::to_string)
}

fn flag(props: &HashMap<String, OwnedVariant>, key: &str, default: bool) -> bool {
    props
        .get(key)
        .and_then(|value| value.downcast_ref::<bool>().ok())
        .unwrap_or(default)
}

fn shortcut(props: &HashMap<String, OwnedVariant>) -> Vec<Vec<String>> {
    let Some(Variant::Array(chords)) = props.get("shortcuts").map(|value| &**value) else {
        return Vec::new();
    };
    chords
        .iter()
        .filter_map(|chord| {
            let Variant::Array(keys) = chord else {
                return None;
            };
            Some(
                keys.iter()
                    .filter_map(|key| match key {
                        Variant::Str(key) => Some(key.to_string()),
                        _ => None,
                    })
                    .collect(),
            )
        })
        .collect()
}

fn node(layout: Layout) -> Result<MenuItem> {
    let (id, props, children) = layout;
    let toggle = match text(&props, "toggle-type").as_deref() {
        Some("checkmark") => Toggle::Checkmark,
        Some("radio") => Toggle::Radio,
        _ => Toggle::None,
    };
    let children = children
        .into_iter()
        .map(|child| {
            let layout = Layout::try_from(child)
                .map_err(|_| Error::invalid("a menu entry is not a layout"))?;
            node(layout)
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(MenuItem {
        id,
        label: text(&props, "label").unwrap_or_default(),
        enabled: flag(&props, "enabled", true),
        visible: flag(&props, "visible", true),
        separator: text(&props, "type").as_deref() == Some("separator"),
        icon_name: text(&props, "icon-name").unwrap_or_default(),
        icon_data: props
            .get("icon-data")
            .and_then(|value| Vec::<u8>::try_from(value.try_clone().ok()?).ok())
            .unwrap_or_default(),
        toggle,
        toggle_state: props
            .get("toggle-state")
            .and_then(|value| value.downcast_ref::<i32>().ok())
            .unwrap_or(-1),
        shortcut: shortcut(&props),
        submenu: text(&props, "children-display").as_deref() == Some("submenu")
            || !children.is_empty(),
        children,
    })
}

fn target(item: &Item) -> Result<(&str, &str)> {
    let menu = item
        .menu
        .as_deref()
        .ok_or_else(|| Error::not_found("this item has no menu"))?;
    Ok((split_key(&item.key).0, menu))
}

/// Read the whole menu of `item`.
pub(crate) fn layout(bus: &Bus, item: &Item) -> Result<Menu> {
    let (service, path) = target(item)?;
    // Many applications build the menu when it is about to show.
    let _ = bus.call::<_, bool>(service, path, MENU_INTERFACE, "AboutToShow", &(0i32,));
    let properties: Vec<String> = Vec::new();
    let (revision, root): (u32, Layout) = bus.call(
        service,
        path,
        MENU_INTERFACE,
        "GetLayout",
        &(0i32, -1i32, properties),
    )?;
    Ok(Menu {
        revision,
        root: node(root)?,
    })
}

pub(crate) fn about_to_show(bus: &Bus, item: &Item, id: i32) -> Result<bool> {
    let (service, path) = target(item)?;
    bus.call(service, path, MENU_INTERFACE, "AboutToShow", &(id,))
}

pub(crate) fn event(bus: &Bus, item: &Item, id: i32, event: MenuEvent) -> Result<()> {
    let (service, path) = target(item)?;
    let data = Variant::from(0i32);
    let timestamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs() as u32)
        .unwrap_or(0);
    bus.call_unit(
        service,
        path,
        MENU_INTERFACE,
        "Event",
        &(id, event.name(), data, timestamp),
    )
}
