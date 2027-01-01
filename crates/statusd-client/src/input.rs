//! The keyboard layouts the top-bar plugin's `top-bar::keyboard` export answers, as the lock screen reads them.
//!
//! The answer says whether the seat tells its layouts (`desktopStateAvailable`); only then does it list the layouts on offer and
//! the one in use. The field names are those the status daemon's records carried on Gnoblin 0.1 (`Metrics.qml`).

use serde_json::Value;

/// Most layouts an answer may list (`Metrics.qml:17`).
pub const MOST_SOURCES: usize = 32;
/// Most bytes in a field of a layout (`Metrics.qml:18`).
pub const MOST_FIELD: usize = 128;

/// One layout of an answer, with the words the compositor and the bar know it by.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Source {
    /// `xkb` or `ibus`.
    pub kind: String,
    /// The layout's id in that kind.
    pub id: String,
    /// The few letters of its face; empty when the answer gave none.
    pub short_name: String,
    /// What the menu and the tooltip say ("English (US)").
    pub display_name: String,
}

/// The layouts of one answer and the one in use.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Layouts {
    pub sources: Vec<Source>,
    pub current: Option<usize>,
}

fn field(value: &Value, key: &str) -> Option<String> {
    let text = value.get(key)?.as_str()?;
    (text.len() <= MOST_FIELD).then(|| text.to_owned())
}

fn source(value: &Value) -> Option<Source> {
    Some(Source {
        kind: field(value, "type")?,
        id: field(value, "id")?,
        short_name: field(value, "shortName")?,
        display_name: field(value, "displayName")?,
    })
}

/// Reads the layouts out of the JSON the `top-bar::keyboard` export answers (`Keyboard::answer` of the top-bar plugin). `Some(None)`
/// is an answer that says the seat's state is not available (or has no such field): the selector is absent then. `None` is an
/// answer whose layouts break the contract: the caller keeps no layouts.
pub fn layouts_of(answer: &Value) -> Option<Option<Layouts>> {
    let Some(available) = answer.get("desktopStateAvailable") else {
        return Some(None);
    };
    if !available.as_bool()? {
        return Some(None);
    }
    let listed = answer.get("inputSources")?.as_array()?;
    if listed.len() > MOST_SOURCES {
        return None;
    }
    let sources = listed.iter().map(source).collect::<Option<Vec<_>>>()?;
    let current = match answer.get("currentInputSource")? {
        Value::Null => None,
        one => {
            let current = source(one)?;
            sources
                .iter()
                .position(|each| each.kind == current.kind && each.id == current.id)
                // The QML falls back to the first row when the current layout is not among those on offer.
                .or(Some(0))
                .filter(|_| !sources.is_empty())
        }
    };
    Some(Some(Layouts { sources, current }))
}

#[cfg(test)]
mod tests {
    use super::*;

    const RECORD: &str = r#"{"protocolVersion":1,"type":"metrics","desktopStateAvailable":true,"inputSources":[{"type":"xkb","id":"gb","shortName":"en","displayName":"English (UK)"},{"type":"xkb","id":"de","shortName":"","displayName":"German"}],"currentInputSource":{"type":"xkb","id":"de","shortName":"","displayName":"German"}}"#;

    fn of(line: &str) -> Option<Option<Layouts>> {
        layouts_of(&serde_json::from_str(line).expect("json"))
    }

    #[test]
    fn a_record_gives_its_layouts_and_the_one_in_use() {
        let layouts = of(RECORD).unwrap().unwrap();
        assert_eq!(layouts.sources.len(), 2);
        assert_eq!(layouts.current, Some(1));
        assert_eq!(layouts.sources[0].display_name, "English (UK)");
        assert_eq!(layouts.sources[1].short_name, "");
    }

    #[test]
    fn a_record_without_desktop_state_has_no_layouts() {
        let line = r#"{"desktopStateAvailable":false,"inputSources":[],"currentInputSource":null}"#;
        assert_eq!(of(line), Some(None));
        assert_eq!(of("{}"), Some(None));
    }

    #[test]
    fn a_current_layout_the_list_lacks_falls_back_to_the_first_row() {
        let line = RECORD.replace(
            r#""currentInputSource":{"type":"xkb","id":"de""#,
            r#""currentInputSource":{"type":"xkb","id":"fr""#,
        );
        assert_eq!(of(&line).unwrap().unwrap().current, Some(0));
    }

    #[test]
    fn no_layout_in_use_is_none() {
        let line = RECORD.replace(
            r#""currentInputSource":{"type":"xkb","id":"de","shortName":"","displayName":"German"}"#,
            r#""currentInputSource":null"#,
        );
        assert_eq!(of(&line).unwrap().unwrap().current, None);
    }

    #[test]
    fn layouts_that_break_the_contract_are_refused() {
        let long = "x".repeat(MOST_FIELD + 1);
        assert_eq!(of(&RECORD.replace("English (UK)", &long)), None);
        let many = format!(
            r#"{{"desktopStateAvailable":true,"inputSources":[{}],"currentInputSource":null}}"#,
            vec![r#"{"type":"xkb","id":"a","shortName":"a","displayName":"A"}"#; MOST_SOURCES + 1]
                .join(",")
        );
        assert_eq!(of(&many), None);
        assert_eq!(of(r#"{"desktopStateAvailable":"yes"}"#), None);
        assert_eq!(of(r#"{"desktopStateAvailable":true}"#), None);
    }
}
