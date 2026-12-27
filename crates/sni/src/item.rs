//! A StatusNotifierItem as plain data.

use bingux_system::{Bus, Props, Result};
use zbus::Variant;

use crate::ITEM_INTERFACE;

/// What kind of thing an item stands for.
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub enum Category {
    ApplicationStatus,
    Communications,
    SystemServices,
    Hardware,
}

impl Category {
    fn parse(text: &str) -> Self {
        match text {
            "Communications" => Self::Communications,
            "SystemServices" => Self::SystemServices,
            "Hardware" => Self::Hardware,
            _ => Self::ApplicationStatus,
        }
    }
}

/// Whether an item wants to be seen.
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub enum Status {
    /// Nothing to report; a tray may hide it.
    Passive,
    Active,
    /// Show the attention icon.
    NeedsAttention,
}

impl Status {
    fn parse(text: &str) -> Self {
        match text {
            "Passive" => Self::Passive,
            "NeedsAttention" => Self::NeedsAttention,
            _ => Self::Active,
        }
    }
}

/// An icon the item draws itself: ARGB32 pixels in network byte order, as
/// the specification sends them.
#[derive(Clone, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub struct Pixmap {
    pub width: u32,
    pub height: u32,
    pub argb: Vec<u8>,
}

impl Pixmap {
    /// The pixels as RGBA, four bytes each.
    pub fn to_rgba(&self) -> Vec<u8> {
        self.argb
            .chunks_exact(4)
            .flat_map(|pixel| [pixel[1], pixel[2], pixel[3], pixel[0]])
            .collect()
    }

    /// Whether the buffer holds `width * height` pixels.
    pub fn is_valid(&self) -> bool {
        self.width > 0
            && self.height > 0
            && self.argb.len() == self.width as usize * self.height as usize * 4
    }
}

#[derive(Clone, PartialEq, Eq, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Tooltip {
    pub icon_name: String,
    pub icon_pixmaps: Vec<Pixmap>,
    pub title: String,
    pub description: String,
}

#[derive(Clone, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub struct Item {
    /// What the watcher registered: the bus name and the object path,
    /// `:1.42/StatusNotifierItem`. Identifies the item in [`crate::Tray`] calls.
    pub key: String,
    /// The item's own identifier, such as the application's name.
    pub id: String,
    pub title: String,
    pub category: Category,
    pub status: Status,
    pub icon_name: String,
    /// A directory to look `icon_name` up in before the icon theme.
    pub icon_theme_path: String,
    pub icon_pixmaps: Vec<Pixmap>,
    pub overlay_icon_name: String,
    pub overlay_icon_pixmaps: Vec<Pixmap>,
    pub attention_icon_name: String,
    pub attention_icon_pixmaps: Vec<Pixmap>,
    pub tooltip: Tooltip,
    /// The item has a menu and no primary action: a click opens the menu.
    pub item_is_menu: bool,
    /// The object path of the item's `com.canonical.dbusmenu`, if it has one.
    pub menu: Option<String>,
}

impl Item {
    /// The icon to draw now: the attention icon while the item needs
    /// attention and has one, else the normal icon. A name, or pixmaps when
    /// there is no name.
    pub fn current_icon(&self) -> (&str, &[Pixmap]) {
        if self.status == Status::NeedsAttention
            && (!self.attention_icon_name.is_empty() || !self.attention_icon_pixmaps.is_empty())
        {
            (&self.attention_icon_name, &self.attention_icon_pixmaps)
        } else {
            (&self.icon_name, &self.icon_pixmaps)
        }
    }

    /// The title a person reads: the tooltip's title when it has one.
    pub fn display_title(&self) -> &str {
        if self.tooltip.title.is_empty() {
            &self.title
        } else {
            &self.tooltip.title
        }
    }
}

/// Split `service/path`.
pub(crate) fn split_key(key: &str) -> (&str, &str) {
    match key.find('/') {
        Some(at) => key.split_at(at),
        None => (key, "/StatusNotifierItem"),
    }
}

fn pixmaps(value: Option<&Variant<'_>>) -> Vec<Pixmap> {
    let Some(Variant::Array(array)) = value else {
        return Vec::new();
    };
    array
        .iter()
        .filter_map(|entry| {
            let Variant::Structure(structure) = entry else {
                return None;
            };
            let [
                Variant::I32(width),
                Variant::I32(height),
                Variant::Array(bytes),
            ] = structure.fields()
            else {
                return None;
            };
            let argb: Vec<u8> = bytes
                .iter()
                .filter_map(|byte| match byte {
                    Variant::U8(byte) => Some(*byte),
                    _ => None,
                })
                .collect();
            let pixmap = Pixmap {
                width: u32::try_from(*width).ok()?,
                height: u32::try_from(*height).ok()?,
                argb,
            };
            // A pixmap whose buffer does not match its size is dropped.
            pixmap.is_valid().then_some(pixmap)
        })
        .collect()
}

fn tooltip(value: Option<&Variant<'_>>) -> Tooltip {
    let Some(Variant::Structure(structure)) = value else {
        return Tooltip::default();
    };
    let fields = structure.fields();
    let text = |index: usize| match fields.get(index) {
        Some(Variant::Str(text)) => text.to_string(),
        _ => String::new(),
    };
    Tooltip {
        icon_name: text(0),
        icon_pixmaps: pixmaps(fields.get(1)),
        title: text(2),
        description: text(3),
    }
}

/// Read the item registered as `key`.
pub(crate) fn read(bus: &Bus, key: &str) -> Result<Item> {
    let (service, path) = split_key(key);
    let props: Props = bus.get_all(service, path, ITEM_INTERFACE)?;
    let value = |name: &str| props.0.get(name).map(|value| &**value);
    let menu = props.path("Menu");
    Ok(Item {
        key: key.to_string(),
        id: props.string("Id"),
        title: props.string("Title"),
        category: Category::parse(&props.string("Category")),
        status: Status::parse(&props.string("Status")),
        icon_name: props.string("IconName"),
        icon_theme_path: props.string("IconThemePath"),
        icon_pixmaps: pixmaps(value("IconPixmap")),
        overlay_icon_name: props.string("OverlayIconName"),
        overlay_icon_pixmaps: pixmaps(value("OverlayIconPixmap")),
        attention_icon_name: props.string("AttentionIconName"),
        attention_icon_pixmaps: pixmaps(value("AttentionIconPixmap")),
        tooltip: tooltip(value("ToolTip")),
        item_is_menu: props.boolean("ItemIsMenu"),
        menu: (menu.len() > 1).then_some(menu),
    })
}
