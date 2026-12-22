//! The records of `bingux-searchd`'s socket, version 1 (`SearchSocket.qml`): newline-delimited JSON, at most 64 KiB a record.
//!
//! The shell sends `query`, `activate` and `cancel` and hears `results`, `error` and `activated`. A record that is not exactly
//! what the protocol says (an unknown field, a result with a bad id) is not skipped: the connection is dropped and made again, as
//! the QML does, so a daemon that speaks another dialect is never half understood.

use serde_json::{Map, Value, json};

pub const VERSION: u64 = 1;
pub const MAX_RECORD_BYTES: usize = 64 * 1024;
pub const MAX_DISPLAY_BYTES: usize = 24 * 1024;
pub const MAX_QUERY_BYTES: usize = 512;
pub const MAX_LIMIT: u64 = 50;
/// How many results a query asks for (`SearchOverlay.resultLimit`).
pub const RESULT_LIMIT: u32 = 20;

/// What a result is (`kind`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Application,
    File,
    Folder,
    Database,
    Calculation,
    Weather,
    Chat,
    Action,
    Command,
}

impl Kind {
    fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "application" => Self::Application,
            "file" => Self::File,
            "folder" => Self::Folder,
            "database" => Self::Database,
            "calculation" => Self::Calculation,
            "weather" => Self::Weather,
            "chat" => Self::Chat,
            "action" => Self::Action,
            "command" => Self::Command,
            _ => return None,
        })
    }
}

/// One row the daemon found.
#[derive(Clone, Debug, PartialEq)]
pub struct SearchResult {
    pub result_id: String,
    /// The application's desktop entry id, for an application result.
    pub desktop_id: Option<String>,
    pub provider_id: String,
    pub kind: Kind,
    pub title: String,
    pub subtitle: String,
    pub icon: String,
    pub score: f64,
}

/// An error code of the daemon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Code {
    InvalidRequest,
    UnsupportedProtocol,
    Unavailable,
    ProviderFailed,
    UnknownResult,
}

impl Code {
    fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "invalid-request" => Self::InvalidRequest,
            "unsupported-protocol" => Self::UnsupportedProtocol,
            "unavailable" => Self::Unavailable,
            "provider-failed" => Self::ProviderFailed,
            "unknown-result" => Self::UnknownResult,
            _ => return None,
        })
    }
}

/// A record the daemon sent.
#[derive(Clone, Debug, PartialEq)]
pub enum Record {
    Results {
        request_id: String,
        complete: bool,
        results: Vec<SearchResult>,
    },
    Error {
        request_id: String,
        code: Code,
    },
    Activated {
        request_id: String,
    },
    /// A record that is valid and means nothing here: the legacy `show-search` and `integration-state`, and the chat records.
    Ignored,
}

/// A record the protocol does not allow: the connection goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rejected;

fn is_control(c: char) -> bool {
    matches!(c, '\u{0}'..='\u{1f}' | '\u{7f}'..='\u{9f}')
}

fn has_only(map: &Map<String, Value>, fields: &[&str]) -> bool {
    map.keys().all(|key| fields.contains(&key.as_str()))
}

/// A request id: 1 to 64 of `A-Za-z0-9_-`.
pub fn is_valid_request_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// A result id: 1 to 128 of `A-Za-z0-9._:-`.
pub fn is_valid_result_id(id: &str) -> bool {
    (1..=128).contains(&id.len())
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ':' | '-'))
}

fn is_valid_provider_id(id: &str) -> bool {
    id.len() <= 64
        && !id.is_empty()
        && id.split('-').all(|word| {
            !word.is_empty()
                && word
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        })
}

fn is_valid_desktop_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 512 && !id.chars().any(|c| c == '/' || is_control(c))
}

fn is_safe_text(text: &str) -> bool {
    text.len() <= MAX_DISPLAY_BYTES && !text.chars().any(is_control)
}

/// Whether `query` may be sent: not blank, at most 512 bytes, no control characters.
pub fn is_valid_query(query: &str) -> bool {
    !query.trim().is_empty() && query.len() <= MAX_QUERY_BYTES && !query.chars().any(is_control)
}

fn result_of(value: &Value) -> Option<SearchResult> {
    let map = value.as_object()?;
    if !has_only(
        map,
        &[
            "resultId",
            "desktopId",
            "providerId",
            "kind",
            "title",
            "subtitle",
            "icon",
            "score",
        ],
    ) {
        return None;
    }
    let text = |key: &str| map.get(key).and_then(Value::as_str);
    let result_id = text("resultId")?;
    let provider_id = text("providerId")?;
    let kind = Kind::parse(text("kind")?)?;
    let (title, subtitle, icon) = (text("title")?, text("subtitle")?, text("icon")?);
    let score = map.get("score")?.as_f64()?;
    let desktop_id = match map.get("desktopId") {
        None => None,
        Some(id) => {
            let id = id.as_str()?;
            if provider_id != "applications"
                || kind != Kind::Application
                || !is_valid_desktop_id(id)
            {
                return None;
            }
            Some(id.to_owned())
        }
    };
    let valid = is_valid_result_id(result_id)
        && is_valid_provider_id(provider_id)
        && is_safe_text(title)
        && is_safe_text(subtitle)
        && is_safe_text(icon)
        && title.len() + subtitle.len() + icon.len() <= MAX_DISPLAY_BYTES
        && score.is_finite()
        && (0.0..=1.0).contains(&score);
    valid.then(|| SearchResult {
        result_id: result_id.to_owned(),
        desktop_id,
        provider_id: provider_id.to_owned(),
        kind,
        title: title.to_owned(),
        subtitle: subtitle.to_owned(),
        icon: icon.to_owned(),
        score,
    })
}

/// Reads one record (a line without its newline).
///
/// # Errors
///
/// The line is too long, is not JSON, or is a record the protocol does not allow.
pub fn parse(line: &str) -> Result<Record, Rejected> {
    if line.len() > MAX_RECORD_BYTES {
        return Err(Rejected);
    }
    let value: Value = serde_json::from_str(line).map_err(|_| Rejected)?;
    let map = value.as_object().ok_or(Rejected)?;
    if map.get("protocolVersion").and_then(Value::as_u64) != Some(VERSION) {
        return Err(Rejected);
    }
    let kind = map.get("type").and_then(Value::as_str).ok_or(Rejected)?;
    let request_id = || {
        map.get("requestId")
            .and_then(Value::as_str)
            .filter(|id| is_valid_request_id(id))
            .map(str::to_owned)
            .ok_or(Rejected)
    };
    match kind {
        "show-search" => {
            let valid = has_only(map, &["protocolVersion", "type", "monotonicUsec"])
                && map
                    .get("monotonicUsec")
                    .and_then(Value::as_str)
                    .is_some_and(|usec| {
                        !usec.is_empty() && usec.chars().all(|c| c.is_ascii_digit())
                    });
            valid.then_some(Record::Ignored).ok_or(Rejected)
        }
        "integration-state" => {
            let valid = has_only(map, &["protocolVersion", "type", "name", "state"])
                && map.get("name").and_then(Value::as_str) == Some("gnoblin-super-release")
                && matches!(
                    map.get("state").and_then(Value::as_str),
                    Some("ready" | "unavailable")
                );
            valid.then_some(Record::Ignored).ok_or(Rejected)
        }
        "results" => {
            if !has_only(
                map,
                &[
                    "protocolVersion",
                    "type",
                    "requestId",
                    "complete",
                    "elapsedUsec",
                    "results",
                ],
            ) {
                return Err(Rejected);
            }
            let complete = map
                .get("complete")
                .and_then(Value::as_bool)
                .ok_or(Rejected)?;
            map.get("elapsedUsec")
                .and_then(Value::as_u64)
                .ok_or(Rejected)?;
            let list = map
                .get("results")
                .and_then(Value::as_array)
                .filter(|list| list.len() as u64 <= MAX_LIMIT)
                .ok_or(Rejected)?;
            let results = list
                .iter()
                .map(|item| result_of(item).ok_or(Rejected))
                .collect::<Result<Vec<_>, _>>()?;
            Ok(Record::Results {
                request_id: request_id()?,
                complete,
                results,
            })
        }
        "error" => {
            let valid = has_only(
                map,
                &["protocolVersion", "type", "requestId", "code", "message"],
            ) && map
                .get("message")
                .and_then(Value::as_str)
                .is_some_and(is_safe_text);
            let code = map
                .get("code")
                .and_then(Value::as_str)
                .and_then(Code::parse)
                .ok_or(Rejected)?;
            if !valid {
                return Err(Rejected);
            }
            Ok(Record::Error {
                request_id: request_id()?,
                code,
            })
        }
        "activated" => {
            if !has_only(map, &["protocolVersion", "type", "requestId"]) {
                return Err(Rejected);
            }
            Ok(Record::Activated {
                request_id: request_id()?,
            })
        }
        "chat-response" | "chat-progress" => {
            let valid = has_only(map, &["protocolVersion", "type", "requestId", "message"])
                && map
                    .get("message")
                    .and_then(Value::as_str)
                    .is_some_and(|message| {
                        !message.trim().is_empty() && message.len() <= 12 * 1024
                    });
            request_id()?;
            valid.then_some(Record::Ignored).ok_or(Rejected)
        }
        _ => Err(Rejected),
    }
}

/// The line that asks for `query`'s results.
pub fn query_record(request_id: &str, query: &str, limit: u32) -> String {
    json!({
        "protocolVersion": VERSION,
        "type": "query",
        "requestId": request_id,
        "query": query,
        "limit": limit,
    })
    .to_string()
}

/// The line that activates a result.
pub fn activate_record(request_id: &str, result_id: &str) -> String {
    json!({
        "protocolVersion": VERSION,
        "type": "activate",
        "requestId": request_id,
        "resultId": result_id,
    })
    .to_string()
}

/// The line that cancels a request.
pub fn cancel_record(request_id: &str) -> String {
    json!({
        "protocolVersion": VERSION,
        "type": "cancel",
        "requestId": request_id,
    })
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn result(id: &str, extra: &str) -> String {
        format!(
            r#"{{"resultId":"{id}","providerId":"applications","kind":"application","title":"Files","subtitle":"Browse","icon":"folder","score":0.9{extra}}}"#
        )
    }

    fn results(body: &str, complete: bool) -> String {
        format!(
            r#"{{"protocolVersion":1,"type":"results","requestId":"q-1-1","complete":{complete},"elapsedUsec":12,"results":[{body}]}}"#
        )
    }

    #[test]
    fn a_results_record_gives_its_rows() {
        let line = results(
            &result("app:files", r#","desktopId":"org.example.Files.desktop""#),
            true,
        );
        let Ok(Record::Results {
            request_id,
            complete,
            results,
        }) = parse(&line)
        else {
            panic!("results");
        };
        assert_eq!(request_id, "q-1-1");
        assert!(complete);
        assert_eq!(results.len(), 1);
        assert_eq!(
            results[0].desktop_id.as_deref(),
            Some("org.example.Files.desktop")
        );
        assert_eq!(results[0].kind, Kind::Application);
    }

    #[test]
    fn a_field_the_protocol_does_not_have_drops_the_connection() {
        assert_eq!(
            parse(&results(&result("a", r#","extra":1"#), true)),
            Err(Rejected)
        );
        let line = r#"{"protocolVersion":1,"type":"activated","requestId":"a-1","more":true}"#;
        assert_eq!(parse(line), Err(Rejected));
    }

    #[test]
    fn a_desktop_id_belongs_to_an_application() {
        let file = r#"{"resultId":"f1","desktopId":"x.desktop","providerId":"files","kind":"file","title":"a","subtitle":"/a","icon":"","score":0.5}"#;
        assert_eq!(parse(&results(file, true)), Err(Rejected));
    }

    #[test]
    fn ids_and_scores_are_checked() {
        assert_eq!(parse(&results(&result("bad id", ""), true)), Err(Rejected));
        let loud = result("a", "").replace("0.9", "1.5");
        assert_eq!(parse(&results(&loud, true)), Err(Rejected));
        let control = result("a", "").replace("Browse", "Br\\u0007owse");
        assert_eq!(parse(&results(&control, true)), Err(Rejected));
    }

    #[test]
    fn errors_activations_and_legacy_records() {
        assert_eq!(
            parse(
                r#"{"protocolVersion":1,"type":"error","requestId":"a-1","code":"unknown-result","message":"gone"}"#
            ),
            Ok(Record::Error {
                request_id: "a-1".to_owned(),
                code: Code::UnknownResult
            })
        );
        assert_eq!(
            parse(r#"{"protocolVersion":1,"type":"activated","requestId":"a-1"}"#),
            Ok(Record::Activated {
                request_id: "a-1".to_owned()
            })
        );
        assert_eq!(
            parse(r#"{"protocolVersion":1,"type":"show-search","monotonicUsec":"12"}"#),
            Ok(Record::Ignored)
        );
        assert_eq!(
            parse(r#"{"protocolVersion":2,"type":"activated","requestId":"a"}"#),
            Err(Rejected)
        );
        assert_eq!(parse("not json"), Err(Rejected));
    }

    #[test]
    fn queries_are_valid_when_they_say_something_and_are_clean() {
        assert!(is_valid_query("fi"));
        assert!(!is_valid_query("   "));
        assert!(!is_valid_query("a\u{7}b"));
        assert!(!is_valid_query(&"a".repeat(513)));
        assert!(is_valid_query(&"a".repeat(512)));
    }

    #[test]
    fn requests_are_the_lines_the_daemon_reads() {
        let line = query_record("q-1", "fi", 20);
        assert_eq!(
            serde_json::from_str::<Value>(&line).unwrap(),
            json!({"protocolVersion":1,"type":"query","requestId":"q-1","query":"fi","limit":20})
        );
        assert!(activate_record("a-1", "app:files").contains(r#""resultId":"app:files""#));
        assert!(cancel_record("q-1").contains(r#""type":"cancel""#));
    }
}
