//! The first-login introduction: what it lists and when it shows (`FirstLoginIntro.qml`).
//!
//! The card shows once. Whether it has is kept in `intro.json` of the plugin's state directory as `{"version":1,"completed":true}`.
//! With no file, a person who already has Bingux files of their own (preferences, the switcher's settings, extensions, the control
//! centre's controls, the emoji picker's recents) is an existing user: the card is recorded as complete and never shows. A file that
//! cannot be read as JSON counts as not completed, and the next dismissal writes it again.

use std::path::{Path, PathBuf};

/// The shortcuts and gestures the card lists, as `(keys, what they do)` (`FirstLoginIntro.qml:18-55`).
pub const ENTRIES: [(&str, &str); 9] = [
    (
        "Super",
        "Tap on its own to open search for apps, files and settings.",
    ),
    ("Super + .", "Pick an emoji for the focused text field."),
    ("Alt + S", "Capture a screenshot or screen recording."),
    (
        "Alt + Tab",
        "Switch windows. Add Shift to go backwards; Super + Tab also works.",
    ),
    (
        "Super + Space",
        "Switch keyboard input source. Add Shift to go backwards.",
    ),
    ("Super + Z", "Snap the focused window into a layout."),
    (
        "Right-click wallpaper",
        "Change the background or display settings.",
    ),
    (
        "Clock",
        "Open the calendar and upcoming events from the top bar.",
    ),
    (
        "Indicators",
        "Open Control Centre from the top bar, with Lock and Power options.",
    ),
];

/// The card's title, body and buttons.
pub const TITLE: &str = "Welcome to Bingux";
pub const BODY: &str =
    "These shortcuts are set up for this desktop. You can open this again from Bingux Settings.";
pub const SETTINGS: &str = "Open Settings";
pub const DISMISS: &str = "Got it";

/// The card's width (`FirstLoginIntro.qml:150`).
pub const WIDTH: f32 = 480.0;

/// What the first look at the state decides.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    /// Show the card.
    Show,
    /// Do not: the person finished it, or is not new.
    Skip,
}

/// Where the plugin keeps what it remembers.
#[derive(Clone, Debug)]
pub struct Paths {
    /// `intro.json`.
    pub state: PathBuf,
    /// Files only a person's own action writes: any of them means an existing user.
    pub user_files: Vec<PathBuf>,
}

impl Paths {
    /// The paths of the environment: `$XDG_STATE_HOME/bingux` (else `~/.local/state/bingux`) and the config directory.
    pub fn from_env() -> Option<Self> {
        let var = |name: &str| {
            std::env::var_os(name)
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
        };
        let home = var("HOME");
        let config =
            var("XDG_CONFIG_HOME").or_else(|| home.as_ref().map(|home| home.join(".config")))?;
        let state = var("XDG_STATE_HOME").or_else(|| home.map(|home| home.join(".local/state")))?;
        let config = config.join("bingux");
        let state = state.join("bingux");
        Some(Self {
            state: state.join("first-login").join("intro.json"),
            user_files: vec![
                config.join("bingux.toml"),
                config.join("switcher.json"),
                config.join("extensions.json"),
                state.join("control-centre").join("controls.json"),
                state.join("emoji").join("recent.json"),
            ],
        })
    }
}

/// Reads the state: whether the card shows. A first run (no file) writes what it decided, as the QML does.
pub fn decide(paths: &Paths) -> Decision {
    match std::fs::read_to_string(&paths.state) {
        Ok(text) => {
            let completed = serde_json::from_str::<serde_json::Value>(&text)
                .ok()
                .and_then(|value| value.get("completed")?.as_bool())
                .unwrap_or(false);
            if completed {
                Decision::Skip
            } else {
                Decision::Show
            }
        }
        Err(_) => {
            let existing = paths.user_files.iter().any(|file| file.is_file());
            let _ = write(&paths.state, existing);
            if existing {
                Decision::Skip
            } else {
                Decision::Show
            }
        }
    }
}

/// Records that the card was dismissed.
pub fn complete(paths: &Paths) -> std::io::Result<()> {
    write(&paths.state, true)
}

/// Writes the state through a temporary file and a rename, in a directory only its owner reaches.
fn write(path: &Path, completed: bool) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    let Some(dir) = path.parent() else {
        return Err(std::io::Error::other("the state file has no directory"));
    };
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    let temporary = path.with_extension("json.part");
    std::fs::write(
        &temporary,
        serde_json::json!({ "version": 1, "completed": completed }).to_string(),
    )?;
    std::fs::rename(&temporary, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(name: &str) -> (Paths, PathBuf) {
        let root = std::env::temp_dir().join(format!("bingux-intro-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        (
            Paths {
                state: root.join("state").join("intro.json"),
                user_files: vec![root.join("bingux.toml")],
            },
            root,
        )
    }

    #[test]
    fn a_new_user_sees_the_card_and_the_state_is_written_as_not_done() {
        let (paths, root) = paths("new");
        assert_eq!(decide(&paths), Decision::Show);
        let text = std::fs::read_to_string(&paths.state).unwrap();
        assert!(text.contains("\"completed\":false"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_person_with_files_of_their_own_is_marked_done_without_a_card() {
        let (paths, root) = paths("existing");
        std::fs::write(&paths.user_files[0], "").unwrap();
        assert_eq!(decide(&paths), Decision::Skip);
        assert!(
            std::fs::read_to_string(&paths.state)
                .unwrap()
                .contains("\"completed\":true")
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_dismissed_card_stays_dismissed() {
        let (paths, root) = paths("done");
        assert_eq!(decide(&paths), Decision::Show);
        complete(&paths).unwrap();
        assert_eq!(decide(&paths), Decision::Skip);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_card_that_was_shown_and_not_dismissed_shows_again() {
        let (paths, root) = paths("again");
        assert_eq!(decide(&paths), Decision::Show);
        assert_eq!(decide(&paths), Decision::Show);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_state_file_that_is_not_json_counts_as_not_completed() {
        let (paths, root) = paths("corrupt");
        std::fs::create_dir_all(paths.state.parent().unwrap()).unwrap();
        std::fs::write(&paths.state, "{ nonsense").unwrap();
        assert_eq!(decide(&paths), Decision::Show);
        complete(&paths).unwrap();
        assert_eq!(decide(&paths), Decision::Skip);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn the_card_lists_nine_shortcuts() {
        assert_eq!(ENTRIES.len(), 9);
        assert_eq!(ENTRIES[3].0, "Alt + Tab");
    }
}
