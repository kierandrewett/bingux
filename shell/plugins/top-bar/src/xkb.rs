//! The words of the keyboard layouts the compositor lists (`InputSourceSelector.qml`: `shortName` and `displayName`).
//!
//! The seat lists its layouts as `kind:id` items (`xkb:us`, `xkb:gb+dvorak`) and nothing else about them. The label on the bar
//! is the layout's code in capitals (`US`, `GB`), with its variant after it (`GB dvorak`), cut to 12 characters as the QML cuts
//! it (`InputSourceSelector.qml:26-31`); the menu and the tooltip say what XKB's registry (`rules/base.xml` of xkeyboard-config)
//! calls the layout ("English (US)", "English (UK, Dvorak)"), and the id when the registry has no such layout or cannot be read.

use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;

use bingux_statusd_client::input::Source;

/// The most characters of a layout's label (`InputSourceSelector.qml:26-31`).
const LABEL_CHARS: usize = 12;

/// Where xkeyboard-config keeps the registry when `XKB_CONFIG_ROOT` does not say.
const ROOTS: [&str; 2] = ["/usr/share/X11/xkb", "/usr/share/xkeyboard-config-2"];

/// XKB's registry of layouts, read the first time a name is looked for, and the names made so far.
pub struct Registry {
    roots: Vec<PathBuf>,
    text: OnceCell<String>,
    made: RefCell<HashMap<String, Source>>,
}

impl Registry {
    /// The registry at `XKB_CONFIG_ROOT` or where xkeyboard-config installs it.
    pub fn open() -> Self {
        let mut roots: Vec<PathBuf> = std::env::var_os("XKB_CONFIG_ROOT")
            .filter(|root| !root.is_empty())
            .map(PathBuf::from)
            .into_iter()
            .collect();
        roots.extend(ROOTS.iter().map(PathBuf::from));
        Self {
            roots,
            text: OnceCell::new(),
            made: RefCell::default(),
        }
    }

    /// A registry that is the document `text`, for tests.
    pub fn from_text(text: &str) -> Self {
        let cell = OnceCell::new();
        let _ = cell.set(text.to_owned());
        Self {
            roots: Vec::new(),
            text: cell,
            made: RefCell::default(),
        }
    }

    fn text(&self) -> &str {
        self.text.get_or_init(|| {
            self.roots
                .iter()
                .find_map(|root| std::fs::read_to_string(root.join("rules/base.xml")).ok())
                .unwrap_or_default()
        })
    }

    /// The layout of the seat's list item `item` (`kind:id`, the id being everything after the first colon). An item with no colon
    /// is taken for an id of an `xkb` source, so that a list is never shorter than the seat's: the seat's `select_input_source`
    /// counts by index.
    pub fn source(&self, item: &str) -> Source {
        if let Some(source) = self.made.borrow().get(item) {
            return source.clone();
        }
        let (kind, id) = item.split_once(':').unwrap_or(("xkb", item));
        let (layout, variant) = match id.split_once('+') {
            Some((layout, variant)) => (layout, Some(variant)),
            None => (id, None),
        };
        let display_name =
            description(self.text(), layout, variant).unwrap_or_else(|| id.to_owned());
        let short = match variant {
            Some(variant) => format!("{} {variant}", layout.to_uppercase()),
            None => layout.to_uppercase(),
        };
        let source = Source {
            kind: kind.to_owned(),
            id: id.to_owned(),
            short_name: short.chars().take(LABEL_CHARS).collect(),
            display_name,
        };
        self.made
            .borrow_mut()
            .insert(item.to_owned(), source.clone());
        source
    }
}

/// The layouts of the seat's list `items` and the one in use, `active` being the seat's index into the list. An index the list
/// does not have counts as the first, as the QML falls back to the first row (`InputSourceSelector.qml:33-44`); no layouts, no
/// layout in use.
pub fn layouts(items: &[String], active: i64, registry: &Registry) -> (Vec<Source>, Option<usize>) {
    let sources: Vec<Source> = items.iter().map(|item| registry.source(item)).collect();
    let current = (!sources.is_empty()).then(|| {
        usize::try_from(active)
            .ok()
            .filter(|index| *index < sources.len())
            .unwrap_or(0)
    });
    (sources, current)
}

/// The index to move to from `current` in a list of `count` layouts, one step forward or back, wrapping at the ends
/// (`InputSourceSelector.qml:105-114`). A list with none leaves nothing to move to.
pub fn cycled(current: Option<usize>, count: usize, backward: bool) -> Option<usize> {
    if count == 0 {
        return None;
    }
    let from = current.filter(|index| *index < count).unwrap_or(0);
    Some(if backward {
        (from + count - 1) % count
    } else {
        (from + 1) % count
    })
}

/// Where the scan of the registry is: outside every layout, in a layout's own item, or in the item of one of its variants.
#[derive(Clone, Copy, PartialEq)]
enum Scope {
    Outside,
    Layout,
    Variant,
}

/// The name and the description a `configItem` gave so far.
#[derive(Default)]
struct Item {
    name: Option<String>,
    text: Option<String>,
}

impl Item {
    fn is(&self, name: &str) -> bool {
        self.name.as_deref() == Some(name)
    }
}

/// The registry's description of `layout`, or of its `variant`, in the XML document `text`.
fn description(text: &str, layout: &str, variant: Option<&str>) -> Option<String> {
    let mut scope = Scope::Outside;
    let (mut own, mut other) = (Item::default(), Item::default());
    let mut rest = text;
    while let Some(open) = rest.find('<') {
        let after = &rest[open + 1..];
        let Some(close) = after.find('>') else {
            break;
        };
        let tag = after[..close].split_whitespace().next().unwrap_or("");
        rest = &after[close + 1..];
        match (tag, scope) {
            ("layout", _) => {
                scope = Scope::Layout;
                own = Item::default();
            }
            ("variant", Scope::Layout | Scope::Variant) => {
                scope = Scope::Variant;
                other = Item::default();
            }
            ("variantList", Scope::Layout) if variant.is_none() && own.is(layout) => {
                return own.text;
            }
            ("name" | "description", Scope::Layout | Scope::Variant) => {
                let end = rest.find('<').unwrap_or(rest.len());
                let words = Some(unescaped(rest[..end].trim()));
                let item = if scope == Scope::Layout {
                    &mut own
                } else {
                    &mut other
                };
                if tag == "name" {
                    item.name = words;
                } else {
                    item.text = words;
                }
            }
            ("/variant", Scope::Variant) => {
                if own.is(layout) && variant.is_some_and(|wanted| other.is(wanted)) {
                    return other.text;
                }
                scope = Scope::Layout;
            }
            ("/layout", _) => {
                if variant.is_none() && own.is(layout) {
                    return own.text;
                }
                scope = Scope::Outside;
            }
            _ => {}
        }
    }
    None
}

/// `text` with the five entities of XML read.
fn unescaped(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

#[cfg(test)]
mod tests {
    use super::*;

    const REGISTRY: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<xkbConfig version="1.1">
  <modelList>
    <model><configItem><name>pc105</name><description>Generic 105-key PC</description></configItem></model>
  </modelList>
  <layoutList>
    <layout>
      <configItem>
        <name>us</name>
        <shortDescription>en</shortDescription>
        <description>English (US)</description>
        <languageList><iso639Id>eng</iso639Id></languageList>
      </configItem>
      <variantList>
        <variant>
          <configItem>
            <name>dvorak</name>
            <description>English (Dvorak)</description>
          </configItem>
        </variant>
      </variantList>
    </layout>
    <layout>
      <configItem>
        <name>gb</name>
        <shortDescription>en</shortDescription>
        <description>English (UK)</description>
      </configItem>
      <variantList>
        <variant>
          <configItem>
            <name>dvorak</name>
            <description>English (UK, Dvorak)</description>
          </configItem>
        </variant>
      </variantList>
    </layout>
    <layout>
      <configItem>
        <name>de</name>
        <description>German</description>
      </configItem>
    </layout>
    <layout>
      <configItem>
        <name>fr</name>
        <description>French &amp; Co</description>
      </configItem>
    </layout>
  </layoutList>
</xkbConfig>"#;

    #[test]
    fn a_layout_has_its_code_in_capitals_and_the_registrys_name() {
        let registry = Registry::from_text(REGISTRY);
        let us = registry.source("xkb:us");
        assert_eq!(
            (us.kind.as_str(), us.id.as_str(), us.short_name.as_str()),
            ("xkb", "us", "US")
        );
        assert_eq!(us.display_name, "English (US)");
        let gb = registry.source("xkb:gb");
        assert_eq!(
            (gb.short_name.as_str(), gb.display_name.as_str()),
            ("GB", "English (UK)")
        );
    }

    #[test]
    fn two_layouts_that_share_a_language_are_told_apart_by_their_labels() {
        let registry = Registry::from_text(REGISTRY);
        assert_ne!(
            registry.source("xkb:us").short_name,
            registry.source("xkb:gb").short_name,
            "the registry's own short description is `en` for both"
        );
    }

    #[test]
    fn a_variant_is_named_by_its_own_description_and_follows_the_code_in_the_label() {
        let registry = Registry::from_text(REGISTRY);
        let dvorak = registry.source("xkb:gb+dvorak");
        assert_eq!(dvorak.id, "gb+dvorak");
        assert_eq!(dvorak.short_name, "GB dvorak");
        assert_eq!(dvorak.display_name, "English (UK, Dvorak)");
        assert_eq!(
            registry.source("xkb:us+dvorak").display_name,
            "English (Dvorak)"
        );
    }

    #[test]
    fn a_layout_with_no_variant_list_and_an_entity_in_its_name_are_read() {
        let registry = Registry::from_text(REGISTRY);
        assert_eq!(registry.source("xkb:de").display_name, "German");
        assert_eq!(registry.source("xkb:fr").display_name, "French & Co");
    }

    #[test]
    fn a_layout_the_registry_lacks_or_a_registry_that_is_empty_names_the_layout_by_its_id() {
        let registry = Registry::from_text(REGISTRY);
        assert_eq!(registry.source("xkb:zz").display_name, "zz");
        assert_eq!(registry.source("xkb:us+nothing").display_name, "us+nothing");
        let empty = Registry::from_text("");
        let us = empty.source("xkb:us");
        assert_eq!(
            (us.short_name.as_str(), us.display_name.as_str()),
            ("US", "us")
        );
    }

    #[test]
    fn the_id_is_everything_after_the_first_colon_and_a_list_never_loses_an_item() {
        let registry = Registry::from_text(REGISTRY);
        let odd = registry.source("ibus:a:b");
        assert_eq!((odd.kind.as_str(), odd.id.as_str()), ("ibus", "a:b"));
        let bare = registry.source("de");
        assert_eq!((bare.kind.as_str(), bare.id.as_str()), ("xkb", "de"));
    }

    #[test]
    fn a_label_is_cut_to_12_characters() {
        let registry = Registry::from_text("");
        assert_eq!(
            registry.source("xkb:us+a-very-long-variant").short_name,
            "US a-very-lo"
        );
    }

    #[test]
    fn the_seats_list_gives_the_layouts_in_its_order_and_the_one_in_use() {
        let registry = Registry::from_text(REGISTRY);
        let items = ["xkb:us".to_owned(), "xkb:gb+dvorak".to_owned()];
        let (sources, current) = layouts(&items, 1, &registry);
        assert_eq!(
            sources.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(),
            ["us", "gb+dvorak"]
        );
        assert_eq!(current, Some(1));
        assert_eq!(
            layouts(&items, 9, &registry).1,
            Some(0),
            "past the end is the first"
        );
        assert_eq!(layouts(&items, -1, &registry).1, Some(0));
        assert_eq!(layouts(&[], 0, &registry), (Vec::new(), None));
    }

    #[test]
    fn the_cycle_goes_forward_and_back_and_wraps() {
        assert_eq!(cycled(Some(0), 3, false), Some(1));
        assert_eq!(cycled(Some(2), 3, false), Some(0));
        assert_eq!(cycled(Some(0), 3, true), Some(2));
        assert_eq!(cycled(Some(2), 3, true), Some(1));
        assert_eq!(
            cycled(None, 3, false),
            Some(1),
            "no layout in use counts as the first"
        );
        assert_eq!(
            cycled(Some(7), 3, false),
            Some(1),
            "so does one past the end"
        );
        assert_eq!(cycled(Some(0), 1, false), Some(0));
        assert_eq!(cycled(None, 0, false), None);
    }
}
