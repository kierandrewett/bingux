//! The preferences file: `[capture]` of `capture.ini` (`CaptureTool.qml:78-95`).
//!
//! It is the file the QML tool wrote as a Qt `Settings` object, so a person's choices carry over. Other sections of the file stay as
//! they are. A write goes to a temporary file beside it and is renamed over it, so a reader never sees half of one.

use std::io;
use std::path::PathBuf;

use crate::options::Options;

/// Where the preferences are kept.
#[derive(Clone, Debug)]
pub struct Store {
    path: PathBuf,
}

impl Store {
    /// The store at `path`.
    pub fn at(path: PathBuf) -> Self {
        Self { path }
    }

    /// The store at the place the environment names ([`Options::path`]); `None` when there is none.
    pub fn from_env() -> Option<Self> {
        Options::path().map(Self::at)
    }

    /// Where the file is.
    pub fn path(&self) -> &std::path::Path {
        &self.path
    }

    /// The preferences in the file: the defaults for a file that is missing, and for each setting that is wrong or absent.
    pub fn load(&self) -> Options {
        std::fs::read_to_string(&self.path)
            .map(|text| Options::from_ini(&text))
            .unwrap_or_default()
    }

    /// Writes `options` into the `[capture]` section, keeping the rest of the file.
    ///
    /// # Errors
    ///
    /// The directory or the file cannot be written.
    pub fn save(&self, options: &Options) -> io::Result<()> {
        let existing = std::fs::read_to_string(&self.path).unwrap_or_default();
        let text = options.into_ini(&existing);
        if let Some(directory) = self.path.parent() {
            std::fs::create_dir_all(directory)?;
        }
        let temporary = self.path.with_extension("ini.tmp");
        std::fs::write(&temporary, text)?;
        std::fs::rename(&temporary, &self.path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn directory(name: &str) -> PathBuf {
        let directory = std::env::temp_dir().join(format!(
            "bingux-capture-store-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&directory);
        directory
    }

    #[test]
    fn a_missing_file_is_the_defaults() {
        let store = Store::at(directory("missing").join("capture.ini"));
        assert_eq!(store.load(), Options::default());
    }

    #[test]
    fn saved_choices_come_back_and_other_sections_stay() {
        let directory = directory("round");
        let store = Store::at(directory.join("bingux").join("capture.ini"));
        std::fs::create_dir_all(store.path().parent().unwrap()).unwrap();
        std::fs::write(store.path(), "[General]\nkeep=me\n").unwrap();
        let mut options = Options::default();
        options.set("kind", "recording").unwrap();
        options.set("delay", "5").unwrap();
        store.save(&options).unwrap();
        assert_eq!(store.load(), options);
        let text = std::fs::read_to_string(store.path()).unwrap();
        assert!(text.contains("[General]\nkeep=me\n"));
        assert!(!store.path().with_extension("ini.tmp").exists());
        let _ = std::fs::remove_dir_all(&directory);
    }
}
