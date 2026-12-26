//! The accounts, the sessions and the remembered choice, read once from `bingux-session` (`GreeterCatalog.qml`).

use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::Value;

/// An account the greeter lists (`bingux-session users`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct User {
    pub name: String,
    #[serde(rename = "displayName", default)]
    pub display_name: String,
    /// The account's picture, a path, or empty.
    #[serde(default)]
    pub icon: String,
    /// The account's exported wallpaper, a path, or empty.
    #[serde(default)]
    pub wallpaper: String,
    /// Whether the blurred copy that sits beside the wallpaper is there (checked where the list is read, off the plugin thread).
    #[serde(skip)]
    pub twin: bool,
}

/// The name a person reads: the display name, else the account's.
impl User {
    pub fn shown(&self) -> &str {
        if self.display_name.is_empty() {
            &self.name
        } else {
            &self.display_name
        }
    }

    /// The account's picture, when it has one.
    pub fn picture(&self) -> Option<PathBuf> {
        (!self.icon.is_empty()).then(|| PathBuf::from(&self.icon))
    }
}

/// The name of the blurred copy of an account's wallpaper, which sits beside the wallpaper (`snapshot.rs` `greeter_image`).
pub const BLURRED_TWIN: &str = "wallpaper-blur";

/// The blurred copy that sits beside `wallpaper`.
pub fn twin_of(wallpaper: &Path) -> Option<PathBuf> {
    wallpaper
        .parent()
        .map(|directory| directory.join(BLURRED_TWIN))
}

/// A `wayland-sessions` entry (`bingux-session sessions`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct Session {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub command: Vec<String>,
    #[serde(rename = "desktopNames", default)]
    pub desktop_names: String,
}

impl Session {
    /// The name a person reads: the entry's name, else its id.
    pub fn shown(&self) -> &str {
        if self.name.is_empty() {
            &self.id
        } else {
            &self.name
        }
    }
}

/// Reads `key` of the JSON object in `text`, or `fallback` when the text is not JSON or has no such key.
pub fn parse<T: for<'de> Deserialize<'de>>(text: &str, key: &str, fallback: T) -> T {
    serde_json::from_str::<Value>(text)
        .ok()
        .and_then(|mut value| value.get_mut(key).map(Value::take))
        .and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or(fallback)
}

/// What the three reads of the greeter found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Catalog {
    pub users: Vec<User>,
    pub sessions: Vec<Session>,
    pub remembered_user: String,
    pub remembered_session: String,
    /// Reads that are still out: the catalog is [`loaded`](Self::loaded) when none is.
    pending: u8,
}

impl Catalog {
    /// A catalog whose three reads (users, sessions, recall) are out.
    pub fn new() -> Self {
        Self {
            pending: 3,
            ..Self::default()
        }
    }

    pub fn loaded(&self) -> bool {
        self.pending == 0
    }

    /// A read came back. Answers whether it was the last.
    pub fn arrived(&mut self) -> bool {
        self.pending = self.pending.saturating_sub(1);
        self.pending == 0
    }

    pub fn user(&self, name: &str) -> Option<&User> {
        self.users.iter().find(|user| user.name == name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn users_come_from_the_users_key_with_the_display_name_and_paths() {
        let users: Vec<User> = parse(
            r#"{"users":[{"name":"luna","displayName":"Luna Lovegood","icon":"/i/luna","wallpaper":"/w/luna/wallpaper"},{"name":"rex"}]}"#,
            "users",
            Vec::new(),
        );
        assert_eq!(users.len(), 2);
        assert_eq!(users[0].shown(), "Luna Lovegood");
        assert_eq!(users[0].picture(), Some(PathBuf::from("/i/luna")));
        assert_eq!(users[1].shown(), "rex", "no display name: the account's");
        assert_eq!(users[1].picture(), None);
        assert_eq!(users[1].wallpaper, "");
    }

    #[test]
    fn sessions_carry_their_command_and_desktop_names() {
        let sessions: Vec<Session> = parse(
            r#"{"sessions":[{"id":"gnoblin","name":"Gnoblin","command":["gnoblin-session"],"desktopNames":"Gnoblin"}]}"#,
            "sessions",
            Vec::new(),
        );
        assert_eq!(sessions[0].command, ["gnoblin-session"]);
        assert_eq!(sessions[0].desktop_names, "Gnoblin");
        assert_eq!(sessions[0].shown(), "Gnoblin");
    }

    #[test]
    fn text_that_is_not_what_was_asked_for_is_the_fallback() {
        assert_eq!(
            parse::<Vec<User>>("not json", "users", Vec::new()),
            Vec::new()
        );
        assert_eq!(parse::<Vec<User>>("{}", "users", Vec::new()), Vec::new());
        assert_eq!(
            parse::<String>(r#"{"user":null}"#, "user", String::new()),
            ""
        );
        assert_eq!(
            parse::<String>(r#"{"user":"ada"}"#, "user", String::new()),
            "ada"
        );
    }

    #[test]
    fn the_catalog_is_loaded_when_the_third_read_arrives() {
        let mut catalog = Catalog::new();
        assert!(!catalog.loaded());
        assert!(!catalog.arrived());
        assert!(!catalog.arrived());
        assert!(catalog.arrived());
        assert!(catalog.loaded());
    }

    #[test]
    fn the_blurred_copy_sits_beside_the_wallpaper() {
        assert_eq!(
            twin_of(Path::new("/var/lib/bingux/greeter/ada/wallpaper")),
            Some(PathBuf::from("/var/lib/bingux/greeter/ada/wallpaper-blur"))
        );
    }
}
