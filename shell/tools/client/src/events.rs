//! What the worker tells the plugin: one JSON object a line on standard output, and the latest one in the state file, written whole
//! so a plugin that reads it never sees half of one. The state file is how a plugin hears of a recording that is still running: a
//! process started for the user has no stream the plugin can read before it ends.

use std::io::Write;
use std::path::PathBuf;

use serde_json::Value;

/// The channel to the plugin.
#[derive(Clone, Debug, Default)]
pub struct Events {
    state: Option<PathBuf>,
    error: std::rc::Rc<std::cell::RefCell<Option<(String, String)>>>,
}

impl Events {
    /// Events that also go to `state` when it is given.
    pub fn new(state: Option<PathBuf>) -> Self {
        Self {
            state,
            error: std::rc::Rc::default(),
        }
    }

    /// The state file, when there is one.
    pub fn state_path(&self) -> Option<&std::path::Path> {
        self.state.as_deref()
    }

    /// The message and the partial file of the last `error` event.
    pub fn last_error(&self) -> Option<(String, String)> {
        self.error.borrow().clone()
    }

    /// Tells the plugin `event`: an object with an `event` member.
    pub fn emit(&self, event: &Value) {
        if event["event"] == "error" {
            let text = |key: &str| event[key].as_str().unwrap_or_default().to_owned();
            *self.error.borrow_mut() = Some((text("message"), text("partial")));
        }
        let line = event.to_string();
        let mut out = std::io::stdout().lock();
        let _ = writeln!(out, "{line}");
        let _ = out.flush();
        if let Some(path) = &self.state {
            let temporary = path.with_extension("tmp");
            if std::fs::write(&temporary, format!("{line}\n")).is_ok() {
                let _ = std::fs::rename(&temporary, path);
            }
        }
    }

    /// `{"event": name, ...fields}`.
    pub fn named(&self, name: &str, fields: Value) {
        let mut object = match fields {
            Value::Object(object) => object,
            _ => serde_json::Map::new(),
        };
        object.insert("event".to_owned(), Value::String(name.to_owned()));
        self.emit(&Value::Object(object));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_state_file_holds_the_latest_event_whole() {
        let path =
            std::env::temp_dir().join(format!("bingux-capture-state-{}.json", std::process::id()));
        let events = Events::new(Some(path.clone()));
        events.named("starting", serde_json::json!({"target": "region"}));
        events.named("recording", serde_json::json!({"path": "/x.mp4"}));
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        let event: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(event["event"], "recording");
        assert_eq!(event["path"], "/x.mp4");
    }
}
