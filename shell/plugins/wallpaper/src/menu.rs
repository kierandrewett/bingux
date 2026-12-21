//! The desktop menu's four entries, and what choosing one does.
//!
//! Each entry names the program it runs. Choosing it looks for that program first: a program that is missing is reported to the
//! person (a notification, "Could not open ...") instead of nothing happening. A program that is found is started detached.
//! The strings and the commands are those of `DesktopMenu.qml`.

use std::path::Path;

/// One entry of the menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// What the row says.
    pub label: &'static str,
    /// The program looked for before the command runs: a name found on `PATH`, or a path.
    pub program: String,
    /// The command line to run.
    pub command: Vec<String>,
    /// The notification's title when `program` is missing.
    pub failure_title: &'static str,
    /// The notification's text when `program` is missing.
    pub failure_detail: &'static str,
}

/// The settings program's detail, for the three entries that open it.
const NO_SETTINGS: &str = "The Bingux Settings program is not installed.";

/// The four entries, in the order the menu lists them. `settings` is the Settings program (`bingux-settings`, or what
/// `BINGUX_SETTINGS_BIN` names).
pub fn entries(settings: &str) -> Vec<Entry> {
    let page = |label, title, page: Option<&str>| {
        let mut command = vec![settings.to_owned()];
        command.extend(page.map(str::to_owned));
        Entry {
            label,
            program: settings.to_owned(),
            command,
            failure_title: title,
            failure_detail: NO_SETTINGS,
        }
    };
    vec![
        Entry {
            label: "Open Terminal",
            program: "xdg-terminal-exec".to_owned(),
            command: vec!["xdg-terminal-exec".to_owned()],
            failure_title: "Could not open Terminal",
            failure_detail: "Install a terminal that provides xdg-terminal-exec.",
        },
        page("Bingux Settings", "Could not open Bingux Settings", None),
        page(
            "Display Settings",
            "Could not open Display Settings",
            Some("display"),
        ),
        page(
            "Change Background\u{2026}",
            "Could not open Change Background",
            Some("background"),
        ),
    ]
}

/// What the menu does to the system. The plugin's own is [`crate::system::System`]; the tests make their own.
pub trait Launcher {
    /// Whether `program` can be run: a name found as an executable file in a directory of `PATH`, or a path that is one.
    fn found(&self, program: &str) -> bool;
    /// Starts `command` detached from the plugin.
    ///
    /// # Errors
    ///
    /// The program could not be started.
    fn start(&self, command: &[String]) -> Result<(), String>;
    /// Tells the person that something failed.
    fn report(&self, title: &str, detail: &str);
    /// Writes a line to the log.
    fn warn(&self, message: &str);
}

/// What choosing an entry came to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The program was started.
    Started,
    /// The program is missing: the person was told.
    Missing,
    /// The program was there and could not be started.
    Failed,
}

/// Runs `entry`: starts its command when its program is there, reports it when it is not.
pub fn dispatch(entry: &Entry, launcher: &dyn Launcher) -> Outcome {
    if !launcher.found(&entry.program) {
        launcher.report(entry.failure_title, entry.failure_detail);
        return Outcome::Missing;
    }
    match launcher.start(&entry.command) {
        Ok(()) => Outcome::Started,
        Err(error) => {
            // The QML starts a program it has found and says nothing of what then happens; a failure here is logged.
            launcher.warn(&format!("{}: {error}", entry.command.join(" ")));
            Outcome::Failed
        }
    }
}

/// Whether `program` is an executable file: by its path when it has a `/`, else in a directory of `path` (the `PATH` value).
pub fn is_on_path(program: &str, path: Option<&std::ffi::OsStr>) -> bool {
    let executable = |file: &Path| {
        use std::os::unix::fs::PermissionsExt;
        file.metadata()
            .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
    };
    if program.is_empty() {
        return false;
    }
    if program.contains('/') {
        return executable(Path::new(program));
    }
    path.is_some_and(|path| {
        std::env::split_paths(path)
            .filter(|dir| !dir.as_os_str().is_empty())
            .any(|dir| executable(&dir.join(program)))
    })
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    #[derive(Default)]
    struct Fake {
        present: Vec<String>,
        started: RefCell<Vec<Vec<String>>>,
        reported: RefCell<Vec<(String, String)>>,
        refuse: bool,
    }

    impl Launcher for Fake {
        fn found(&self, program: &str) -> bool {
            self.present.iter().any(|present| present == program)
        }

        fn start(&self, command: &[String]) -> Result<(), String> {
            if self.refuse {
                return Err("no".to_owned());
            }
            self.started.borrow_mut().push(command.to_vec());
            Ok(())
        }

        fn report(&self, title: &str, detail: &str) {
            self.reported
                .borrow_mut()
                .push((title.to_owned(), detail.to_owned()));
        }

        fn warn(&self, _message: &str) {}
    }

    #[test]
    fn the_menu_has_the_four_entries_with_the_qml_s_words() {
        let list = entries("bingux-settings");
        let labels: Vec<&str> = list.iter().map(|entry| entry.label).collect();
        assert_eq!(
            labels,
            [
                "Open Terminal",
                "Bingux Settings",
                "Display Settings",
                "Change Background\u{2026}"
            ]
        );
        assert_eq!(list[0].command, ["xdg-terminal-exec"]);
        assert_eq!(list[1].command, ["bingux-settings"]);
        assert_eq!(list[2].command, ["bingux-settings", "display"]);
        assert_eq!(list[3].command, ["bingux-settings", "background"]);
        assert_eq!(list[3].program, "bingux-settings");
    }

    #[test]
    fn a_program_that_is_there_is_started_and_nothing_is_said() {
        let launcher = Fake {
            present: vec!["bingux-settings".to_owned()],
            ..Fake::default()
        };
        let list = entries("bingux-settings");
        assert_eq!(dispatch(&list[2], &launcher), Outcome::Started);
        assert_eq!(
            *launcher.started.borrow(),
            vec![vec!["bingux-settings".to_owned(), "display".to_owned()]]
        );
        assert!(launcher.reported.borrow().is_empty());
    }

    #[test]
    fn a_missing_program_is_reported_with_its_own_words_and_nothing_is_started() {
        let launcher = Fake::default();
        let list = entries("bingux-settings");
        for (entry, title, detail) in [
            (
                &list[0],
                "Could not open Terminal",
                "Install a terminal that provides xdg-terminal-exec.",
            ),
            (
                &list[1],
                "Could not open Bingux Settings",
                "The Bingux Settings program is not installed.",
            ),
            (
                &list[2],
                "Could not open Display Settings",
                "The Bingux Settings program is not installed.",
            ),
            (
                &list[3],
                "Could not open Change Background",
                "The Bingux Settings program is not installed.",
            ),
        ] {
            assert_eq!(dispatch(entry, &launcher), Outcome::Missing);
            assert_eq!(
                launcher.reported.borrow().last().cloned(),
                Some((title.to_owned(), detail.to_owned()))
            );
        }
        assert!(launcher.started.borrow().is_empty());
    }

    #[test]
    fn a_program_that_is_found_and_will_not_start_is_not_called_missing() {
        let launcher = Fake {
            present: vec!["xdg-terminal-exec".to_owned()],
            refuse: true,
            ..Fake::default()
        };
        assert_eq!(dispatch(&entries("x")[0], &launcher), Outcome::Failed);
        assert!(launcher.reported.borrow().is_empty());
    }

    #[test]
    fn a_program_is_found_by_name_on_path_or_by_its_path() {
        let dir = tempfile::tempdir().expect("a directory");
        let tool = dir.path().join("a-tool");
        std::fs::write(&tool, "#!/bin/sh\n").expect("written");
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).expect("mode");
        let plain = dir.path().join("a-file");
        std::fs::write(&plain, "x").expect("written");
        let path = std::env::join_paths([Path::new("/nowhere"), dir.path()]).expect("a path");

        assert!(is_on_path("a-tool", Some(&path)));
        assert!(!is_on_path("a-file", Some(&path)), "not executable");
        assert!(!is_on_path("a-tool", None));
        assert!(!is_on_path("", Some(&path)));
        assert!(is_on_path(tool.to_str().expect("utf-8"), None));
        assert!(!is_on_path(plain.to_str().expect("utf-8"), None));
        assert!(!is_on_path("/nowhere/a-tool", Some(&path)));
    }
}
