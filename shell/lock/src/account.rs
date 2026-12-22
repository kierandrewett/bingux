//! The account the screen is for: the user's name and picture, the wallpaper and what they can sign in with besides a
//! password. They come from `bingux-session`, as the QML lock reads them (`LockAuthentication.qml:85-134`), each read on a
//! thread of its own with the result posted back; a missing program or a reply that is not what was expected leaves the
//! defaults.

use std::path::PathBuf;
use std::process::{Command, Stdio};

use serde_json::Value;

/// The account's login name (`$USER`).
pub fn login_name() -> String {
    std::env::var("USER")
        .or_else(|_| std::env::var("LOGNAME"))
        .unwrap_or_default()
}

/// What the account shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Account {
    /// The name under the picture.
    pub display_name: String,
    /// The account's picture.
    pub picture: Option<PathBuf>,
}

fn ask(arguments: &[&str]) -> Option<Value> {
    let output = Command::new("bingux-session")
        .args(arguments)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    serde_json::from_slice(&output.stdout).ok()
}

/// The user's display name and picture: the entry of `bingux-session users` whose `name` is `login`.
pub fn read_account(login: &str) -> Option<Account> {
    parse_account(&ask(&["users"])?, login)
}

fn parse_account(reply: &Value, login: &str) -> Option<Account> {
    let user = reply
        .get("users")?
        .as_array()?
        .iter()
        .find(|user| user.get("name").and_then(Value::as_str) == Some(login))?;
    let display = user
        .get("displayName")
        .and_then(Value::as_str)
        .filter(|name| !name.is_empty())
        .unwrap_or(login);
    let picture = user
        .get("icon")
        .and_then(Value::as_str)
        .filter(|icon| !icon.is_empty())
        .map(PathBuf::from);
    Some(Account {
        display_name: display.to_owned(),
        picture,
    })
}

/// The wallpaper: an absolute path from `bingux-session wallpaper`.
pub fn read_wallpaper() -> Option<PathBuf> {
    parse_wallpaper(&ask(&["wallpaper"])?)
}

fn parse_wallpaper(reply: &Value) -> Option<PathBuf> {
    let path = reply.get("wallpaper")?.as_str()?;
    path.starts_with('/').then(|| PathBuf::from(path))
}

/// What the account can sign in with besides a password: `(fingerprint, face)`.
pub fn read_biometrics(login: &str) -> (bool, bool) {
    ask(&["biometrics", login, "bingux-lock"])
        .map_or((false, false), |reply| parse_biometrics(&reply))
}

fn parse_biometrics(reply: &Value) -> (bool, bool) {
    let flag = |key: &str| reply.get(key).and_then(Value::as_bool) == Some(true);
    (flag("fingerprint"), flag("face"))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn the_account_is_the_user_with_the_login_name() {
        let reply = json!({"users": [
            {"name": "other", "displayName": "Other", "icon": "/icons/other"},
            {"name": "ada", "displayName": "Ada Lovelace", "icon": "/icons/ada"},
        ]});
        assert_eq!(
            parse_account(&reply, "ada"),
            Some(Account {
                display_name: "Ada Lovelace".to_owned(),
                picture: Some(PathBuf::from("/icons/ada")),
            })
        );
        assert_eq!(parse_account(&reply, "nobody"), None);
    }

    #[test]
    fn an_account_with_no_display_name_shows_its_login() {
        let reply = json!({"users": [{"name": "ada", "displayName": "", "icon": ""}]});
        let account = parse_account(&reply, "ada").expect("account");
        assert_eq!(account.display_name, "ada");
        assert_eq!(account.picture, None);
    }

    #[test]
    fn only_an_absolute_wallpaper_path_counts() {
        assert_eq!(
            parse_wallpaper(&json!({"wallpaper": "/usr/share/bg.png"})),
            Some(PathBuf::from("/usr/share/bg.png"))
        );
        assert_eq!(parse_wallpaper(&json!({"wallpaper": "bg.png"})), None);
        assert_eq!(parse_wallpaper(&json!({"wallpaper": 3})), None);
        assert_eq!(parse_wallpaper(&json!({})), None);
    }

    #[test]
    fn biometrics_need_a_literal_true() {
        assert_eq!(
            parse_biometrics(&json!({"fingerprint": true, "face": false})),
            (true, false)
        );
        assert_eq!(
            parse_biometrics(&json!({"fingerprint": "yes", "face": true})),
            (false, true)
        );
        assert_eq!(parse_biometrics(&json!([])), (false, false));
    }
}
