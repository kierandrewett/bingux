//! What the plugin is told: its `config.kdl` block and the environment.
//!
//! ```kdl
//! desktop-items {
//!     path "/path/to/libbingux_shell_desktop_items.so"
//!     outputs "primary"   // "primary": the files show on the primary output; "all": on every output
//!     icon-size 64        // a grid level of the file view: 48, 64, 96, 128 or 192
//!     folder "/path"      // the folder shown; default: the XDG desktop folder
//! }
//! ```

use std::path::PathBuf;

use gnoblin::config::Block;

/// On which outputs the files show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outputs {
    /// The primary output (else the first enabled one).
    Primary,
    /// Every enabled output: each draws the folder and keeps the places of its own files.
    All,
}

/// The icon sizes of the file view's grid.
pub const ICON_SIZES: [u16; 5] = [48, 64, 96, 128, 192];

/// The plugin's settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    /// Which outputs show the files.
    pub outputs: Outputs,
    /// The icon size, one of [`ICON_SIZES`].
    pub icon_px: u16,
    /// The folder the block names.
    pub folder: Option<PathBuf>,
    /// `BINGUX_DESKTOP_DIR`: the folder, for tests and development; it wins over the block.
    pub folder_override: Option<PathBuf>,
    /// `BINGUX_DESKTOP_STATE`: the file the places of the files are kept in, for tests and development.
    pub state: Option<PathBuf>,
    /// `BINGUX_REDUCED_MOTION=1`.
    pub reduced_motion: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            outputs: Outputs::Primary,
            icon_px: 64,
            folder: None,
            folder_override: None,
            state: None,
            reduced_motion: false,
        }
    }
}

/// The keys the block takes.
const KNOWN: [&str; 5] = ["path", "prefix", "outputs", "icon-size", "folder"];

impl Config {
    /// The settings the environment alone gives, for a block that could not be read.
    pub fn from_env(env: &dyn Fn(&str) -> Option<String>) -> Self {
        let mut config = Config::default();
        config.read_env(env);
        config
    }

    fn read_env(&mut self, env: &dyn Fn(&str) -> Option<String>) {
        let path = |name: &str| {
            env(name)
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
        };
        self.folder_override = path("BINGUX_DESKTOP_DIR");
        self.state = path("BINGUX_DESKTOP_STATE");
        self.reduced_motion = env("BINGUX_REDUCED_MOTION").is_some_and(|value| value == "1");
    }

    /// The settings of `block`, with `env` read for the variables. A key that is wrong is ignored and its problem returned, so
    /// the plugin starts with what it can read and says what it could not.
    pub fn from_block(block: &Block, env: &dyn Fn(&str) -> Option<String>) -> (Self, Vec<String>) {
        let mut config = Config::default();
        let mut problems = Vec::new();
        for problem in block.unknown(&KNOWN) {
            problems.push(problem.to_string());
        }
        match block.get("outputs") {
            Ok(Some(node)) => match node.string() {
                Ok("primary") => config.outputs = Outputs::Primary,
                Ok("all") => config.outputs = Outputs::All,
                Ok(other) => problems.push(format!(
                    "outputs: `{other}` is not `primary` or `all`; the primary output is used"
                )),
                Err(problem) => problems.push(problem.to_string()),
            },
            Ok(None) => {}
            Err(problem) => problems.push(problem.to_string()),
        }
        match block.get("icon-size") {
            Ok(Some(node)) => match node.int() {
                Ok(px) if ICON_SIZES.iter().any(|size| i64::from(*size) == px) => {
                    config.icon_px = px as u16;
                }
                Ok(px) => problems.push(format!(
                    "icon-size: {px} is not one of 48, 64, 96, 128 or 192; 64 is used"
                )),
                Err(problem) => problems.push(problem.to_string()),
            },
            Ok(None) => {}
            Err(problem) => problems.push(problem.to_string()),
        }
        match block.get("folder") {
            Ok(Some(node)) => match node.string() {
                Ok(path) if path.starts_with('/') => config.folder = Some(PathBuf::from(path)),
                Ok(path) => problems.push(format!(
                    "folder: `{path}` is not an absolute path; the desktop folder is used"
                )),
                Err(problem) => problems.push(problem.to_string()),
            },
            Ok(None) => {}
            Err(problem) => problems.push(problem.to_string()),
        }
        config.read_env(env);
        (config, problems)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str, env: &[(&str, &str)]) -> (Config, Vec<String>) {
        let block = Block::from_records(text).expect("a block");
        let env: Vec<(String, String)> = env
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        Config::from_block(&block, &|name| {
            env.iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.clone())
        })
    }

    #[test]
    fn the_defaults_are_the_primary_output_at_64_px() {
        let (config, problems) = parse("", &[]);
        assert_eq!(config, Config::default());
        assert!(problems.is_empty());
        assert_eq!(config.outputs, Outputs::Primary);
        assert_eq!(config.icon_px, 64);
    }

    #[test]
    fn the_environment_names_the_folder_and_the_state_file() {
        let (config, _) = parse(
            "",
            &[
                ("BINGUX_DESKTOP_DIR", "/tmp/d"),
                ("BINGUX_DESKTOP_STATE", "/tmp/s.json"),
                ("BINGUX_REDUCED_MOTION", "1"),
            ],
        );
        assert_eq!(config.folder_override, Some(PathBuf::from("/tmp/d")));
        assert_eq!(config.state, Some(PathBuf::from("/tmp/s.json")));
        assert!(config.reduced_motion);
    }
}
