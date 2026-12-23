//! The approval of global shortcuts: the requests the desktop portal's shortcuts provider makes, and what the person decided.
//!
//! The provider asks for one request (`window-tools::shortcuts request ID JSON`), reads its result about every 200 ms
//! (`result ID`) and cancels it when the application that asked goes away (`cancel ID`). One request is on screen at a time; a
//! second is refused until the first ends. A finished request stays 120 s so the provider can read the decision.

use std::time::{Duration, Instant};

use serde_json::{Value, json};

/// The most shortcuts one request names.
pub const MOST: usize = 64;
/// How long a finished request is remembered.
pub const KEEP_FINISHED: Duration = Duration::from_secs(120);

/// One shortcut an application asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shortcut {
    pub id: String,
    pub description: String,
    /// The keys the application suggests, `""` for none.
    pub accelerator: String,
}

/// Where a request is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Pending,
    Approved,
    Denied,
    Cancelled,
}

impl State {
    fn name(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Approved => "approved",
            Self::Denied => "denied",
            Self::Cancelled => "cancelled",
        }
    }
}

/// One request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub id: String,
    /// `bind` for a first request, `configure` to change what was allowed.
    pub mode: String,
    /// The application's name.
    pub name: String,
    pub shortcuts: Vec<Shortcut>,
    pub state: State,
    /// The shortcuts allowed, as `(id, accelerator)`.
    pub approved: Vec<(String, String)>,
    finished: Option<Instant>,
}

impl Request {
    /// What the dialog's title says.
    pub fn title(&self) -> String {
        let verb = if self.mode == "configure" {
            "Change shortcuts for "
        } else {
            "Allow shortcuts for "
        };
        format!("{verb}{}", self.name)
    }

    /// Whether a person can say Allow: at least one shortcut has keys.
    pub fn approvable(&self) -> bool {
        self.shortcuts
            .iter()
            .any(|shortcut| !shortcut.accelerator.is_empty())
    }
}

/// The requests, and which one is on screen.
#[derive(Debug, Default)]
pub struct Requests {
    records: Vec<Request>,
    active: Option<String>,
}

fn id_is_valid(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

/// A request's JSON read, or why it is not one.
fn parse(raw: &str) -> Result<(String, String, Vec<Shortcut>), String> {
    let parsed: Value = serde_json::from_str(raw).map_err(|_| "Request is not JSON".to_owned())?;
    let mode = parsed.get("mode").and_then(Value::as_str).unwrap_or("");
    if mode != "bind" && mode != "configure" {
        return Err("Unknown shortcut mode".to_owned());
    }
    let request = parsed.get("request").unwrap_or(&Value::Null);
    let name = request.get("name").and_then(Value::as_str).unwrap_or("");
    if name.is_empty() {
        return Err("Request needs a name".to_owned());
    }
    let list = request
        .get("shortcuts")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    if list.is_empty() || list.len() > MOST {
        return Err(format!("Request needs 1 to {MOST} shortcuts"));
    }
    let mut shortcuts = Vec::with_capacity(list.len());
    for entry in list {
        let (Some(id), Some(accelerator)) = (
            entry.get("id").and_then(Value::as_str),
            entry.get("accelerator").and_then(Value::as_str),
        ) else {
            return Err("Each shortcut needs an id and an accelerator".to_owned());
        };
        shortcuts.push(Shortcut {
            id: id.to_owned(),
            description: entry
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
            accelerator: accelerator.to_owned(),
        });
    }
    Ok((mode.to_owned(), name.to_owned(), shortcuts))
}

fn refusal(message: &str) -> Value {
    json!({ "ok": false, "error": message })
}

impl Requests {
    fn prune(&mut self, now: Instant) {
        self.records.retain(|record| {
            record
                .finished
                .is_none_or(|finished| now.duration_since(finished) <= KEEP_FINISHED)
        });
    }

    /// The request on screen.
    pub fn active(&self) -> Option<&Request> {
        let id = self.active.as_ref()?;
        self.records.iter().find(|record| &record.id == id)
    }

    /// `request ID JSON`: `{"ok":true}`, or `{"ok":false,"error":...}`.
    pub fn begin(&mut self, id: &str, raw: &str, now: Instant) -> Value {
        if !id_is_valid(id) {
            return refusal("Invalid request ID");
        }
        self.prune(now);
        if self.records.iter().any(|record| record.id == id) {
            return refusal("Request ID already used");
        }
        if self.active.is_some() {
            return refusal("Another shortcut request is pending");
        }
        let (mode, name, shortcuts) = match parse(raw) {
            Ok(parsed) => parsed,
            Err(error) => return refusal(&error),
        };
        self.records.push(Request {
            id: id.to_owned(),
            mode,
            name,
            shortcuts,
            state: State::Pending,
            approved: Vec::new(),
            finished: None,
        });
        self.active = Some(id.to_owned());
        json!({ "ok": true })
    }

    /// `result ID`: `{"id","state","approved"}`, `unknown` for no such request.
    pub fn result(&mut self, id: &str, now: Instant) -> Value {
        self.prune(now);
        let Some(record) = self.records.iter().find(|record| record.id == id) else {
            return json!({ "id": id, "state": "unknown" });
        };
        let approved: Vec<Value> = if record.state == State::Approved {
            record
                .approved
                .iter()
                .map(|(id, accelerator)| json!({ "id": id, "accelerator": accelerator }))
                .collect()
        } else {
            Vec::new()
        };
        json!({ "id": id, "state": record.state.name(), "approved": approved })
    }

    /// The active request ends in `state`; the shortcuts with keys are the approved ones when it is approved.
    fn finish(&mut self, state: State, now: Instant) {
        let Some(id) = self.active.take() else {
            return;
        };
        if let Some(record) = self.records.iter_mut().find(|record| record.id == id) {
            record.state = state;
            if state == State::Approved {
                record.approved = record
                    .shortcuts
                    .iter()
                    .filter(|shortcut| !shortcut.accelerator.is_empty())
                    .map(|shortcut| (shortcut.id.clone(), shortcut.accelerator.clone()))
                    .collect();
            }
            record.finished = Some(now);
        }
    }

    /// "Allow". Nothing happens when no shortcut has keys. Returns whether the request ended.
    pub fn approve(&mut self, now: Instant) -> bool {
        if !self.active().is_some_and(Request::approvable) {
            return false;
        }
        self.finish(State::Approved, now);
        true
    }

    /// "Deny", Escape, or the card leaving: returns whether a request ended.
    pub fn deny(&mut self, now: Instant) -> bool {
        let pending = self.active.is_some();
        self.finish(State::Denied, now);
        pending
    }

    /// `cancel ID`: the application went away.
    pub fn cancel(&mut self, id: &str, now: Instant) -> Value {
        if self.active.as_deref() != Some(id) {
            return refusal("Request is not pending");
        }
        self.finish(State::Cancelled, now);
        json!({ "ok": true })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(mode: &str) -> String {
        json!({
            "mode": mode,
            "request": {
                "name": "Recorder",
                "shortcuts": [
                    { "id": "start", "description": "Start", "accelerator": "CTRL+F9" },
                    { "id": "stop", "accelerator": "" },
                ],
            },
        })
        .to_string()
    }

    #[test]
    fn a_request_is_pending_until_a_person_allows_it_and_the_keys_it_has_are_approved() {
        let now = Instant::now();
        let mut requests = Requests::default();
        assert_eq!(
            requests.begin("r1", &request("bind"), now),
            json!({ "ok": true })
        );
        assert_eq!(requests.result("r1", now)["state"], "pending");
        assert_eq!(
            requests.active().expect("on screen").title(),
            "Allow shortcuts for Recorder"
        );
        assert!(requests.approve(now));
        let result = requests.result("r1", now);
        assert_eq!(result["state"], "approved");
        assert_eq!(
            result["approved"],
            json!([{ "id": "start", "accelerator": "CTRL+F9" }])
        );
        assert!(requests.active().is_none());
    }

    #[test]
    fn configure_changes_the_title_and_a_denied_request_approves_nothing() {
        let now = Instant::now();
        let mut requests = Requests::default();
        requests.begin("r1", &request("configure"), now);
        assert_eq!(
            requests.active().expect("on screen").title(),
            "Change shortcuts for Recorder"
        );
        assert!(requests.deny(now));
        let result = requests.result("r1", now);
        assert_eq!(
            (result["state"].as_str(), &result["approved"]),
            (Some("denied"), &json!([]))
        );
        assert!(!requests.deny(now), "nothing is left to deny");
    }

    #[test]
    fn a_request_with_no_keys_cannot_be_allowed() {
        let now = Instant::now();
        let mut requests = Requests::default();
        let raw = json!({ "mode": "bind", "request": { "name": "A", "shortcuts": [{ "id": "x", "accelerator": "" }] } });
        requests.begin("r1", &raw.to_string(), now);
        assert!(!requests.active().expect("on screen").approvable());
        assert!(!requests.approve(now));
        assert_eq!(requests.result("r1", now)["state"], "pending");
    }

    #[test]
    fn one_request_is_on_screen_at_a_time_and_an_id_is_used_once() {
        let now = Instant::now();
        let mut requests = Requests::default();
        requests.begin("r1", &request("bind"), now);
        assert_eq!(
            requests.begin("r2", &request("bind"), now)["error"],
            "Another shortcut request is pending"
        );
        requests.deny(now);
        assert_eq!(
            requests.begin("r1", &request("bind"), now)["error"],
            "Request ID already used"
        );
        assert_eq!(
            requests.begin("bad id", &request("bind"), now)["error"],
            "Invalid request ID"
        );
        assert_eq!(
            requests.begin("r2", &request("bind"), now),
            json!({ "ok": true })
        );
    }

    #[test]
    fn a_request_that_is_not_valid_is_refused_with_the_reason() {
        let now = Instant::now();
        let mut requests = Requests::default();
        for (raw, error) in [
            ("nonsense".to_owned(), "Request is not JSON"),
            (
                json!({ "mode": "other", "request": {} }).to_string(),
                "Unknown shortcut mode",
            ),
            (
                json!({ "mode": "bind", "request": { "shortcuts": [] } }).to_string(),
                "Request needs a name",
            ),
            (
                json!({ "mode": "bind", "request": { "name": "A", "shortcuts": [] } }).to_string(),
                "Request needs 1 to 64 shortcuts",
            ),
            (
                json!({ "mode": "bind", "request": { "name": "A", "shortcuts": [{ "id": "x" }] } })
                    .to_string(),
                "Each shortcut needs an id and an accelerator",
            ),
        ] {
            assert_eq!(requests.begin("r1", &raw, now), refusal(error), "{raw}");
        }
        assert!(
            requests.active().is_none(),
            "a refused request is never on screen"
        );
    }

    #[test]
    fn cancel_ends_the_pending_request_only_and_a_finished_one_is_forgotten_after_two_minutes() {
        let now = Instant::now();
        let mut requests = Requests::default();
        requests.begin("r1", &request("bind"), now);
        assert_eq!(
            requests.cancel("other", now)["error"],
            "Request is not pending"
        );
        assert_eq!(requests.cancel("r1", now), json!({ "ok": true }));
        assert_eq!(requests.result("r1", now)["state"], "cancelled");
        assert_eq!(
            requests.cancel("r1", now)["error"],
            "Request is not pending"
        );
        assert_eq!(
            requests.result("r1", now + KEEP_FINISHED + Duration::from_secs(1))["state"],
            "unknown"
        );
        assert_eq!(
            requests.result("never", now),
            json!({ "id": "never", "state": "unknown" })
        );
    }
}
