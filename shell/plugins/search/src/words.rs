//! What the card says, in the words of the QML shell.

use crate::protocol::Code;

pub const PLACEHOLDER: &str = "Search apps, files, web…";
pub const SEARCHING: &str = "Searching";
pub const OPENING: &str = "Opening";
pub const ENTER_TEXT: &str = "Enter search text.";
pub const INVALID_TEXT: &str = "Search text is invalid.";
pub const UNAVAILABLE: &str = "Search unavailable.";
pub const SOURCES_UNAVAILABLE: &str = "Some search sources are unavailable.";
pub const TIMED_OUT: &str = "Opening timed out. Try again.";
pub const CLEAR: &str = "Clear search";
pub const CLEAR_TIP: &str = "Clear search · Ctrl+L selects the query";
pub const ENGINE: &str = "DuckDuckGo";
pub const PREVIEW: &str = "Preview";
pub const HIDE: &str = "Hide";
pub const NOT_AVAILABLE: &str = "Search is not available";
pub const RECONNECTING: &str = "Search keeps trying to reconnect.";
pub const NO_RESULTS: &str = "No results";
pub const TRY_ANOTHER: &str = "Try a different word, or fewer words.";
pub const TRY_AGAIN: &str = "Try again";
pub const OPEN: &str = "Open";
pub const PIN: &str = "Pin to dock";
pub const UNPIN: &str = "Unpin from dock";
pub const APPLICATION_MENU: &str = "Application menu";

/// What an error code of the daemon is called to a person (`errorMessage`).
pub fn error_message(code: Code) -> &'static str {
    match code {
        Code::Unavailable => "Search unavailable.",
        Code::UnknownResult => "Result unavailable.",
        Code::InvalidRequest | Code::ProviderFailed => "Search failed.",
        Code::UnsupportedProtocol => "Search needs an update.",
    }
}

/// What a command that did not run says.
pub fn could_not_run(command: &str) -> String {
    format!("Could not run {command}.")
}

/// A message as a body title shows it, without the period that ends it.
pub fn without_period(message: &str) -> &str {
    message.strip_suffix('.').unwrap_or(message)
}

/// The label of a provider under a featured row (`SearchResult.providerLabel`).
pub fn provider_label(provider_id: &str) -> String {
    match provider_id {
        "applications" => "Applications".to_owned(),
        "files" => "Files".to_owned(),
        "calculation" => "Calculator".to_owned(),
        "weather" => "Weather".to_owned(),
        "ai" => "Assistant".to_owned(),
        "" => "Search".to_owned(),
        other => crate::groups::title_case(other),
    }
}
