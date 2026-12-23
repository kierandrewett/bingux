//! The file chooser of the desktop portal: Save As of a capture's notification and the Save to row's folder. Gnoblin does not serve
//! `FileChooser` (`docs/guides/desktop-services.md`, "What Gnoblin serves"); the portal service routes it to the backend that does,
//! so a program asks the portal and a program that is not Gnoblin answers.

use std::collections::HashMap;

use zbus::blocking::{Connection, MessageIterator};
use zbus::zvariant::{OwnedValue, Value};
use zbus::{MatchRule, message::Type};

const DESTINATION: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";

/// What to ask the user for.
pub enum Chooser<'a> {
    /// A place to save a file called `name`.
    Save { title: &'a str, name: &'a str },
    /// An existing folder.
    Folder { title: &'a str },
}

/// A request's handle token: the portal names the request by it, so two requests under one token would share a path and an answer.
/// The process number tells one program from another, the count one request of a program from the next.
fn token() -> String {
    static REQUESTS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let count = REQUESTS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("capture{:x}_{count}", std::process::id())
}

/// Opens the chooser and waits for the answer: the paths chosen, or `None` when the user cancelled.
pub fn choose(chooser: &Chooser<'_>) -> Result<Option<Vec<String>>, String> {
    let fail =
        |error: &dyn std::fmt::Display| format!("The file chooser could not be opened: {error}");
    let conn = Connection::session().map_err(|error| fail(&error))?;
    let token = token();
    let sender = conn
        .unique_name()
        .map(|name| name.as_str().trim_start_matches(':').replace('.', "_"))
        .ok_or_else(|| fail(&"no bus name"))?;
    let request = format!("{PATH}/request/{sender}/{token}");
    // The answer is a signal on the request's path, which may come as soon as the call returns: listen first.
    let rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .interface("org.freedesktop.portal.Request")
        .map_err(|error| fail(&error))?
        .member("Response")
        .map_err(|error| fail(&error))?
        .path(request.as_str())
        .map_err(|error| fail(&error))?
        .build();
    let responses =
        MessageIterator::for_match_rule(rule, &conn, None).map_err(|error| fail(&error))?;
    let mut options: HashMap<&str, Value<'_>> = HashMap::new();
    options.insert("handle_token", Value::from(token.as_str()));
    options.insert("modal", Value::from(true));
    let (method, title) = match chooser {
        Chooser::Save { title, name } => {
            options.insert("current_name", Value::from(*name));
            ("SaveFile", *title)
        }
        Chooser::Folder { title } => {
            options.insert("directory", Value::from(true));
            ("OpenFile", *title)
        }
    };
    conn.call_method(
        Some(DESTINATION),
        PATH,
        Some("org.freedesktop.portal.FileChooser"),
        method,
        &("", title, options),
    )
    .map_err(|error| fail(&error))?;
    let mut responses = responses;
    if let Some(message) = responses.next() {
        let message = message.map_err(|error| fail(&error))?;
        let (code, results): (u32, HashMap<String, OwnedValue>) =
            message.body().deserialize().map_err(|error| fail(&error))?;
        if code != 0 {
            return Ok(None);
        }
        let uris = results
            .get("uris")
            .and_then(|value| Vec::<String>::try_from(value.try_clone().ok()?).ok())
            .unwrap_or_default();
        return Ok(Some(
            uris.iter().filter_map(|uri| uri_to_path(uri)).collect(),
        ));
    }
    Err(fail(&"the portal went away"))
}

/// The path a `file://` URI names (percent-encoding undone), or `None` for any other URI.
pub fn uri_to_path(uri: &str) -> Option<String> {
    let rest = uri.strip_prefix("file://")?;
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    let bytes = rest.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[index + 1..index + 3]).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            index += 3;
        } else {
            out.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(out).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_uri_becomes_a_path_with_its_escapes_undone() {
        assert_eq!(
            uri_to_path("file:///home/ada/My%20Shots/a.png").as_deref(),
            Some("/home/ada/My Shots/a.png")
        );
        assert_eq!(uri_to_path("file:///x%C3%A9").as_deref(), Some("/xé"));
        assert_eq!(uri_to_path("https://example.org/a"), None);
    }

    #[test]
    fn each_request_has_a_token_of_its_own() {
        let (first, second) = (token(), token());
        assert_ne!(first, second);
        assert!(first.starts_with("capture"));
        assert!(
            first
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_'),
            "a handle token is letters, digits and underscores: {first}"
        );
    }
}
