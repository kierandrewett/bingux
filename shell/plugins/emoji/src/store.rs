//! What the picker remembers: the recents and the skin tone (`EmojiPicker.qml:462-499`).
//!
//! Two small JSON files in the state directory, `$XDG_STATE_HOME/bingux/emoji` (else `~/.local/state/bingux/emoji`), which is
//! created private (mode 700) and written whole through a temporary file and a rename, so a crash leaves the old file or the
//! new one and never half of one. A file that is missing or wrong is read as nothing: the recents start empty and the tone
//! is the plain one.

use std::io;
use std::path::{Path, PathBuf};

use crate::catalogue::RECENT_MOST;

/// A recent glyph longer than this is not one (`value.length < 64`).
const GLYPH_MOST: usize = 64;

/// The state directory of the picker.
#[derive(Clone, Debug)]
pub struct Store {
    dir: PathBuf,
}

impl Store {
    /// A store in `dir`.
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    /// The store of the environment, or `None` when there is no home to keep it in.
    pub fn from_env() -> Option<Self> {
        let var = |name: &str| {
            std::env::var_os(name)
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
        };
        let state =
            var("XDG_STATE_HOME").or_else(|| var("HOME").map(|home| home.join(".local/state")))?;
        Some(Self::new(state.join("bingux").join("emoji")))
    }

    /// The directory.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// What the QML picker wrote, newest first: `<state>/quickshell/<kind>/<shell id>/emoji/<name>`, which is where
    /// `Quickshell.statePath("../<md5 of shell.qml>/emoji")` put it (`EmojiHost.qml:27`). The shell's id depends on where
    /// Quickshell ran, so every folder of that shape is looked at and the file written last is the one.
    fn legacy(&self, name: &str) -> Option<String> {
        let state = self.dir.parent()?.parent()?.join("quickshell");
        let mut found: Option<(std::time::SystemTime, PathBuf)> = None;
        for kind in std::fs::read_dir(&state).ok()?.flatten() {
            let Ok(shells) = std::fs::read_dir(kind.path()) else {
                continue;
            };
            for shell in shells.flatten() {
                let path = shell.path().join("emoji").join(name);
                let Ok(written) = std::fs::metadata(&path).and_then(|meta| meta.modified()) else {
                    continue;
                };
                if found.as_ref().is_none_or(|(latest, _)| written > *latest) {
                    found = Some((written, path));
                }
            }
        }
        std::fs::read_to_string(found?.1).ok()
    }

    /// The text of the file `name`: the plugin's own, else the QML's.
    fn read(&self, name: &str) -> Option<String> {
        std::fs::read_to_string(self.dir.join(name))
            .ok()
            .or_else(|| self.legacy(name))
    }

    fn recent_path(&self) -> PathBuf {
        self.dir.join("recent.json")
    }

    fn tone_path(&self) -> PathBuf {
        self.dir.join("skin-tone.json")
    }

    /// The recents, newest first.
    pub fn load_recent(&self) -> Vec<String> {
        let Some(text) = self.read("recent.json") else {
            return Vec::new();
        };
        let Ok(serde_json::Value::Array(values)) = serde_json::from_str(&text) else {
            return Vec::new();
        };
        values
            .into_iter()
            .filter_map(|value| match value {
                serde_json::Value::String(text) if text.encode_utf16().count() < GLYPH_MOST => {
                    Some(text)
                }
                _ => None,
            })
            .take(RECENT_MOST)
            .collect()
    }

    /// The skin tone, 0 to 5.
    pub fn load_tone(&self) -> usize {
        self.read("skin-tone.json")
            .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
            .and_then(|value| value.as_u64())
            .filter(|tone| *tone <= 5)
            .map_or(0, |tone| tone as usize)
    }

    /// Writes the recents.
    ///
    /// # Errors
    ///
    /// The directory or the file could not be written.
    pub fn save_recent(&self, recent: &[String]) -> io::Result<()> {
        self.write(&self.recent_path(), &serde_json::to_string(recent)?)
    }

    /// Writes the skin tone.
    ///
    /// # Errors
    ///
    /// The directory or the file could not be written.
    pub fn save_tone(&self, tone: usize) -> io::Result<()> {
        self.write(&self.tone_path(), &tone.to_string())
    }

    fn write(&self, path: &Path, text: &str) -> io::Result<()> {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&self.dir)?;
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("state");
        let temporary = self.dir.join(format!(".{name}.tmp"));
        std::fs::write(&temporary, text)?;
        std::fs::rename(&temporary, path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("bingux-emoji-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn what_is_saved_is_loaded_and_the_directory_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = scratch("roundtrip");
        let store = Store::new(dir.join("emoji"));
        let recent = vec!["😀".to_owned(), "👍🏽".to_owned()];
        store.save_recent(&recent).unwrap();
        store.save_tone(3).unwrap();
        assert_eq!(store.load_recent(), recent);
        assert_eq!(store.load_tone(), 3);
        let mode = std::fs::metadata(store.dir()).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
        assert!(!store.dir().join(".recent.json.tmp").exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_missing_or_wrong_file_is_nothing() {
        let dir = scratch("wrong");
        let store = Store::new(dir.clone());
        assert!(store.load_recent().is_empty());
        assert_eq!(store.load_tone(), 0);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("recent.json"), "{\"not\": \"a list\"}").unwrap();
        std::fs::write(dir.join("skin-tone.json"), "9").unwrap();
        assert!(store.load_recent().is_empty());
        assert_eq!(store.load_tone(), 0, "a tone past 5 is not one");
        std::fs::write(
            dir.join("recent.json"),
            format!("[\"😀\", 3, \"{}\", \"👍\"]", "x".repeat(64)),
        )
        .unwrap();
        assert_eq!(store.load_recent(), ["😀", "👍"]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_recents_the_qml_wrote_are_read_until_the_plugin_has_its_own() {
        // `EmojiHost.qml:27`: `<state>/quickshell/by-shell/<md5>/emoji`, the folder named by where Quickshell ran.
        let state = scratch("legacy");
        let old = state.join("quickshell/by-shell/0123abcd/emoji");
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("recent.json"), "[\"🎉\", \"👍\"]").unwrap();
        std::fs::write(old.join("skin-tone.json"), "2").unwrap();
        let store = Store::new(state.join("bingux/emoji"));
        assert_eq!(store.load_recent(), ["🎉", "👍"]);
        assert_eq!(store.load_tone(), 2);
        store.save_recent(&["😀".to_owned()]).unwrap();
        assert_eq!(store.load_recent(), ["😀"], "the plugin's own file wins");
        assert_eq!(
            store.load_tone(),
            2,
            "a file it has not written is still the QML's"
        );
        let _ = std::fs::remove_dir_all(state);
    }

    #[test]
    fn more_than_32_recents_are_cut() {
        let dir = scratch("many");
        let store = Store::new(dir.clone());
        let many: Vec<String> = (0..40).map(|i| format!("e{i}")).collect();
        store.save_recent(&many).unwrap();
        assert_eq!(store.load_recent().len(), RECENT_MOST);
        let _ = std::fs::remove_dir_all(dir);
    }
}
