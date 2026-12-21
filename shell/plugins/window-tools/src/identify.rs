//! The display labels' request and numbering (`IdentifyState.qml`).
//!
//! A request is a JSON array of 1 to 16 distinct connector names, each 1 to 128 characters of letters, digits, dot, underscore and
//! dash. The labels are numbered in the order of the request starting at 1; a connector that is not an output keeps its number,
//! reserved, and draws nowhere. A new request replaces the labels and restarts the hold; a change in the outputs clears them.

use std::time::Duration;

/// The most connectors a request names.
pub const MOST_CONNECTORS: usize = 16;
/// The longest connector name.
pub const MOST_LENGTH: usize = 128;
/// How long the labels stay (`holdDuration`, `IdentifyState.qml:101`).
pub const HOLD: Duration = Duration::from_millis(5000);

/// The text of the answer to a request that is not valid.
pub const INVALID: &str = "Identify takes 1 to 16 unique connector names";

fn is_connector(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MOST_LENGTH
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

/// The connectors of a request, or `None` when the payload is not a valid one.
pub fn parse(payload: &str) -> Option<Vec<String>> {
    let value: serde_json::Value = serde_json::from_str(payload).ok()?;
    let list = value.as_array()?;
    if list.is_empty() || list.len() > MOST_CONNECTORS {
        return None;
    }
    let mut names: Vec<String> = Vec::with_capacity(list.len());
    for entry in list {
        let name = entry.as_str()?;
        if !is_connector(name) || names.iter().any(|seen| seen == name) {
            return None;
        }
        names.push(name.to_owned());
    }
    Some(names)
}

/// The labels of the last request.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Labels {
    connectors: Vec<String>,
}

impl Labels {
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether any label is up.
    pub fn shown(&self) -> bool {
        !self.connectors.is_empty()
    }

    /// Replaces the labels with a request's connectors.
    pub fn set(&mut self, connectors: Vec<String>) {
        self.connectors = connectors;
    }

    /// Takes every label away.
    pub fn clear(&mut self) {
        self.connectors.clear();
    }

    /// The number on `connector`, or `None` when it carries no label or is not among `outputs`.
    pub fn number_for(&self, connector: &str, outputs: &[String]) -> Option<u32> {
        if !outputs.iter().any(|output| output == connector) {
            return None;
        }
        let at = self.connectors.iter().position(|name| name == connector)?;
        Some(at as u32 + 1)
    }

    /// The connectors of the request that exist: what a successful answer lists.
    pub fn labelled(&self, outputs: &[String]) -> Vec<String> {
        self.connectors
            .iter()
            .filter(|name| outputs.contains(name))
            .cloned()
            .collect()
    }
}

/// The answer to a valid request: `{"ok":true,"labelled":[...]}`.
pub fn answer_ok(labelled: &[String]) -> String {
    serde_json::json!({ "ok": true, "labelled": labelled }).to_string()
}

/// The answer to an invalid one.
pub fn answer_invalid() -> String {
    serde_json::json!({ "ok": false, "error": INVALID }).to_string()
}

/// The answer to a hide.
pub fn answer_hidden() -> String {
    serde_json::json!({ "ok": true }).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn outputs(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn a_list_of_connectors_is_a_request() {
        assert_eq!(
            parse(r#"["DP-1","HDMI-A-2"]"#),
            Some(outputs(&["DP-1", "HDMI-A-2"]))
        );
    }

    #[test]
    fn a_request_that_is_not_valid_is_refused_whole() {
        for payload in [
            "[]",
            "nonsense",
            r#"{"a":1}"#,
            r#"["DP-1","DP-1"]"#,
            r#"["DP 1"]"#,
            r#"[""]"#,
            r#"[1]"#,
        ] {
            assert_eq!(parse(payload), None, "{payload}");
        }
        let many =
            serde_json::to_string(&(0..17).map(|n| format!("c{n}")).collect::<Vec<_>>()).unwrap();
        assert_eq!(parse(&many), None);
        let long = serde_json::to_string(&["a".repeat(129)]).unwrap();
        assert_eq!(parse(&long), None);
        let longest = serde_json::to_string(&["a".repeat(128)]).unwrap();
        assert!(parse(&longest).is_some());
    }

    #[test]
    fn numbers_follow_the_request_and_a_missing_output_keeps_its_number() {
        let mut labels = Labels::new();
        labels.set(outputs(&["DP-1", "GONE-1", "HDMI-A-1"]));
        let present = outputs(&["DP-1", "HDMI-A-1"]);
        assert_eq!(labels.number_for("DP-1", &present), Some(1));
        assert_eq!(labels.number_for("GONE-1", &present), None);
        assert_eq!(labels.number_for("HDMI-A-1", &present), Some(3));
        assert_eq!(labels.labelled(&present), outputs(&["DP-1", "HDMI-A-1"]));
    }

    #[test]
    fn an_output_with_no_label_has_no_number_and_cleared_labels_have_none() {
        let mut labels = Labels::new();
        labels.set(outputs(&["DP-1"]));
        let present = outputs(&["DP-1", "DP-2"]);
        assert_eq!(labels.number_for("DP-2", &present), None);
        labels.clear();
        assert!(!labels.shown());
        assert_eq!(labels.number_for("DP-1", &present), None);
    }

    #[test]
    fn the_answers_are_the_ones_settings_reads() {
        let value = |text: String| serde_json::from_str::<serde_json::Value>(&text).unwrap();
        assert_eq!(
            value(answer_ok(&outputs(&["DP-1"]))),
            serde_json::json!({"ok": true, "labelled": ["DP-1"]})
        );
        assert_eq!(
            value(answer_invalid()),
            serde_json::json!({"ok": false, "error": INVALID})
        );
        assert_eq!(value(answer_hidden()), serde_json::json!({"ok": true}));
    }
}
