//! Where the Bingux programs a plugin starts are installed.
//!
//! A plugin is a library in the compositor's process, and a login started by a display manager or by bsm gives that process no
//! `BINGUX_*` variables and no command-link folder on `PATH`. The installer puts the programs in `<prefix>/bin` and
//! `<prefix>/libexec/bingux`. Nothing tells a plugin where its own library is installed: Gnoblin loads an unlinked copy of the
//! file, and the `path` of a block is the host's key, which `Gnoblin::config` leaves out. So the block of every plugin that starts a
//! program says the prefix (`prefix "/usr"`; the installer writes the install's own), and [`init`] reads it. One rule for every
//! plugin:
//!
//! - a variable (`BINGUX_SETTINGS_BIN`, `BINGUX_AUDIO_METER`, `BINGUX_HELPER_BIN`, `BINGUX_HELPER_DIR`) names the program or
//!   folder when it is set and not empty: an override for tests and development;
//! - else the copy under the block's `prefix`, when there is one (`<prefix>/bin/NAME` for a command, `<prefix>/libexec/bingux/NAME`
//!   for a private program such as `bingux-shell-client`);
//! - else the bare name, which `PATH` resolves (a block with no `prefix`, as in a build folder's own config).

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use gnoblin::Gnoblin;

/// The folder under `<prefix>` that holds the Python helpers (`preview-document.py`, `launch-application.py`).
const HELPERS: &str = "libexec/bingux/shell";

/// The folder under `<prefix>` that holds the private programs (`bingux-shell-client`, `bingux-image-clipboard`).
const LIBEXEC: &str = "libexec/bingux";

static INSTALL: OnceLock<Install> = OnceLock::new();

/// The prefix the shell is installed under, if the plugin's block names one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Install {
    prefix: Option<PathBuf>,
}

impl Install {
    /// The install under `prefix` (`~/` is the home folder, as in the rest of `config.kdl`). An empty prefix is none.
    #[must_use]
    pub fn from_prefix(prefix: &str) -> Self {
        let prefix = expand_home(prefix);
        Self {
            prefix: (!prefix.as_os_str().is_empty()).then_some(prefix),
        }
    }

    /// The prefix, when the block named one.
    #[must_use]
    pub fn prefix(&self) -> Option<&Path> {
        self.prefix.as_deref()
    }

    /// The program `name`: the variable `var` when it is set, else `<prefix>/bin/<name>` when that file exists, else `name`.
    #[must_use]
    pub fn program(&self, var: &str, name: &str) -> String {
        self.program_with(std::env::var(var).ok(), name)
    }

    fn program_with(&self, set: Option<String>, name: &str) -> String {
        if let Some(program) = set.filter(|program| !program.is_empty()) {
            return program;
        }
        if let Some(prefix) = &self.prefix {
            let installed = prefix.join("bin").join(name);
            if installed.is_file() {
                return installed.to_string_lossy().into_owned();
            }
        }
        name.to_owned()
    }

    /// The private program `name`: the variable `var` when it is set and not empty, else `<prefix>/libexec/bingux/<name>` when that
    /// file exists, else `name`.
    #[must_use]
    pub fn libexec(&self, var: &str, name: &str) -> String {
        self.libexec_with(std::env::var(var).ok(), name)
    }

    fn libexec_with(&self, set: Option<String>, name: &str) -> String {
        if let Some(program) = set.filter(|program| !program.is_empty()) {
            return program;
        }
        if let Some(prefix) = &self.prefix {
            let installed = prefix.join(LIBEXEC).join(name);
            if installed.is_file() {
                return installed.to_string_lossy().into_owned();
            }
        }
        name.to_owned()
    }

    /// The folder of the Python helpers: `BINGUX_HELPER_DIR` when set, else `<prefix>/libexec/bingux/shell` when it exists.
    #[must_use]
    pub fn helper_dir(&self) -> Option<String> {
        self.helper_dir_with(std::env::var("BINGUX_HELPER_DIR").ok())
    }

    fn helper_dir_with(&self, set: Option<String>) -> Option<String> {
        if let Some(dir) = set.filter(|dir| !dir.is_empty()) {
            return Some(dir);
        }
        let dir = self.prefix.as_ref()?.join(HELPERS);
        dir.is_dir().then(|| dir.to_string_lossy().into_owned())
    }
}

/// Reads `prefix` from the plugin's own block in `config.kdl` and keeps it for [`program`] and [`helper_dir`]. A plugin's `run`
/// calls it before it makes anything that starts a program, and [`start`](crate::start) calls it too; the first call decides. A
/// block with no `prefix`, or one the plugin cannot read, leaves the lookups to the variables and `PATH`.
pub fn init(g: &Gnoblin) {
    let _ = INSTALL.get_or_init(|| {
        let prefix = g.config().ok().and_then(|block| {
            block
                .get("prefix")
                .ok()
                .flatten()
                .and_then(|node| node.string().ok().map(str::to_owned))
        });
        prefix.map_or_else(Install::default, |prefix| Install::from_prefix(&prefix))
    });
}

/// `~/` is the home folder in a block's `prefix` (Gnoblin's own rule for its paths).
fn expand_home(path: &str) -> PathBuf {
    match (path.strip_prefix("~/"), std::env::var_os("HOME")) {
        (Some(rest), Some(home)) => Path::new(&home).join(rest),
        _ => PathBuf::from(path),
    }
}

/// What a plugin finds before it has read its block: no prefix. It is not stored, so a plugin that asks for a program before it calls
/// [`init`] gets the bare name and the call to [`init`] that follows still reads the block.
static NONE: Install = Install { prefix: None };

fn current() -> &'static Install {
    INSTALL.get().unwrap_or(&NONE)
}

/// The program `name` for this plugin: see [`Install::program`].
#[must_use]
pub fn program(var: &str, name: &str) -> String {
    current().program(var, name)
}

/// The private program `name` for this plugin: see [`Install::libexec`].
#[must_use]
pub fn libexec_program(var: &str, name: &str) -> String {
    current().libexec(var, name)
}

/// The folder of the Python helpers for this plugin: see [`Install::helper_dir`].
#[must_use]
pub fn helper_dir() -> Option<String> {
    current().helper_dir()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn install_in(name: &str) -> (PathBuf, Install) {
        let root =
            std::env::temp_dir().join(format!("bingux-install-{name}-{}", std::process::id()));
        std::fs::create_dir_all(root.join("bin")).expect("bin");
        std::fs::create_dir_all(root.join(HELPERS)).expect("helpers");
        std::fs::write(root.join("bin/bingux-settings"), "").expect("program");
        let install = Install::from_prefix(&root.to_string_lossy());
        (root, install)
    }

    #[test]
    fn a_prefix_is_taken_as_written_and_an_empty_one_is_none() {
        for prefix in ["/usr", "/opt/bingux", "/home/user/.local/share/bingux"] {
            assert_eq!(
                Install::from_prefix(prefix).prefix(),
                Some(Path::new(prefix))
            );
        }
        assert_eq!(Install::from_prefix("").prefix(), None);
        assert_eq!(Install::default().prefix(), None);
    }

    #[test]
    fn a_program_is_the_variable_then_the_installed_copy_then_its_name() {
        let (root, install) = install_in("program");
        assert_eq!(
            install.program_with(Some("/x/settings".into()), "bingux-settings"),
            "/x/settings"
        );
        let installed = root
            .join("bin/bingux-settings")
            .to_string_lossy()
            .into_owned();
        assert_eq!(install.program_with(None, "bingux-settings"), installed);
        assert_eq!(
            install.program_with(Some(String::new()), "bingux-settings"),
            installed,
            "an empty variable is not set"
        );
        assert_eq!(
            install.program_with(None, "bingux-audio-meter"),
            "bingux-audio-meter",
            "not installed: left to PATH"
        );
        assert_eq!(
            Install::default().program_with(None, "bingux-settings"),
            "bingux-settings"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_private_program_is_the_variable_then_the_libexec_copy_then_its_name() {
        let (root, install) = install_in("libexec");
        std::fs::create_dir_all(root.join(LIBEXEC)).expect("libexec");
        std::fs::write(root.join(LIBEXEC).join("bingux-shell-client"), "").expect("program");
        let installed = root
            .join(LIBEXEC)
            .join("bingux-shell-client")
            .to_string_lossy()
            .into_owned();
        assert_eq!(
            install.libexec_with(Some("/x/client".into()), "bingux-shell-client"),
            "/x/client"
        );
        assert_eq!(install.libexec_with(None, "bingux-shell-client"), installed);
        assert_eq!(
            install.libexec_with(None, "bingux-image-clipboard"),
            "bingux-image-clipboard",
            "not installed: left to PATH"
        );
        assert_eq!(
            Install::default().libexec_with(None, "bingux-shell-client"),
            "bingux-shell-client"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn the_helper_folder_is_the_variable_then_the_installed_one() {
        let (root, install) = install_in("helpers");
        let installed = root.join(HELPERS).to_string_lossy().into_owned();
        assert_eq!(
            install.helper_dir_with(Some("/dev/helpers".into())),
            Some("/dev/helpers".into())
        );
        assert_eq!(install.helper_dir_with(None), Some(installed));
        assert_eq!(Install::default().helper_dir_with(None), None);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_home_path_is_expanded() {
        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
            assert_eq!(expand_home("~/a/b"), home.join("a/b"));
        }
        assert_eq!(expand_home("/a/b"), PathBuf::from("/a/b"));
    }
}
