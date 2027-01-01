//! Where the files lie: the cells the desktop keeps for them between sessions.
//!
//! The file is `bingux/desktop-items.json` under `$XDG_STATE_HOME` (`~/.local/state`), written with the folder's own file names:
//!
//! ```json
//! { "version": 1, "outputs": { "primary": { "notes.txt": [0, 0], "firefox.desktop": [0, 1] } } }
//! ```
//!
//! Each key under `outputs` is an output the files show on (`primary`, or a connector when the files show on every output),
//! each value the cell, `[column, line]`, of a file by name. A file that is gone keeps its cell until a file of that name comes
//! back. A file that cannot be read or written is logged by the caller and leaves the places in memory as they are.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use bingux_ui::files::Cell;

/// The cells of the files of one output, by file name.
pub type Cells = BTreeMap<String, Cell>;

/// The file the places are kept in: `$XDG_STATE_HOME/bingux/desktop-items.json`.
pub fn default_path(env: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    let state = env("XDG_STATE_HOME")
        .filter(|path| path.starts_with('/'))
        .map(PathBuf::from)
        .or_else(|| {
            env("HOME")
                .filter(|home| home.starts_with('/'))
                .map(|home| PathBuf::from(home).join(".local/state"))
        })?;
    Some(state.join("bingux/desktop-items.json"))
}

/// The cells of every output, and the file they are saved in.
pub struct Store {
    path: Option<PathBuf>,
    outputs: RefCell<BTreeMap<String, Arc<Cells>>>,
}

impl Store {
    /// The places saved in `path`; a file that is missing, or is not what the plugin wrote, is no places.
    pub fn load(path: Option<PathBuf>) -> (Self, Option<String>) {
        let mut problem = None;
        let outputs = match path.as_deref().map(std::fs::read_to_string) {
            Some(Ok(text)) => match parse(&text) {
                Ok(outputs) => outputs,
                Err(why) => {
                    problem = Some(format!("the places of the files were not read: {why}"));
                    BTreeMap::new()
                }
            },
            Some(Err(error)) if error.kind() != std::io::ErrorKind::NotFound => {
                problem = Some(format!("the places of the files were not read: {error}"));
                BTreeMap::new()
            }
            _ => BTreeMap::new(),
        };
        (
            Self {
                path,
                outputs: RefCell::new(outputs),
            },
            problem,
        )
    }

    /// The cells of the files of `output`.
    pub fn cells(&self, output: &str) -> Arc<Cells> {
        self.outputs
            .borrow()
            .get(output)
            .cloned()
            .unwrap_or_default()
    }

    /// Puts files in cells of `output` and saves. Returns what went wrong in saving, when something did.
    pub fn place(&self, output: &str, placed: &[(String, Cell)]) -> Option<String> {
        {
            let mut outputs = self.outputs.borrow_mut();
            let mut cells = outputs
                .get(output)
                .map_or_else(Cells::new, |cells| (**cells).clone());
            for (name, cell) in placed {
                cells.insert(name.clone(), *cell);
            }
            outputs.insert(output.to_owned(), Arc::new(cells));
        }
        self.save().err()
    }

    fn save(&self) -> Result<(), String> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        write(path, &render(&self.outputs.borrow())).map_err(|error| {
            format!(
                "the places of the files were not saved in {}: {error}",
                path.display()
            )
        })
    }
}

fn render(outputs: &BTreeMap<String, Arc<Cells>>) -> String {
    let outputs: serde_json::Map<String, serde_json::Value> = outputs
        .iter()
        .map(|(output, cells)| {
            let cells: serde_json::Map<String, serde_json::Value> = cells
                .iter()
                .map(|(name, (column, line))| (name.clone(), serde_json::json!([column, line])))
                .collect();
            (output.clone(), serde_json::Value::Object(cells))
        })
        .collect();
    let mut text =
        serde_json::to_string_pretty(&serde_json::json!({ "version": 1, "outputs": outputs }))
            .unwrap_or_default();
    text.push('\n');
    text
}

fn parse(text: &str) -> Result<BTreeMap<String, Arc<Cells>>, String> {
    let value: serde_json::Value = serde_json::from_str(text).map_err(|error| error.to_string())?;
    let outputs = value
        .get("outputs")
        .and_then(serde_json::Value::as_object)
        .ok_or("there is no `outputs`")?;
    let mut all = BTreeMap::new();
    for (output, files) in outputs {
        let Some(files) = files.as_object() else {
            continue;
        };
        let mut cells = Cells::new();
        for (name, cell) in files {
            let place = cell.as_array().and_then(|cell| match cell.as_slice() {
                [column, line] => Some((
                    u32::try_from(column.as_u64()?).ok()?,
                    u32::try_from(line.as_u64()?).ok()?,
                )),
                _ => None,
            });
            if let Some(place) = place {
                cells.insert(name.clone(), place);
            }
        }
        all.insert(output.clone(), Arc::new(cells));
    }
    Ok(all)
}

/// Writes `text` to `path` through a file beside it that is then renamed over it, so a reader never sees half of it.
fn write(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let mut partial = path.as_os_str().to_owned();
    partial.push(".part");
    let partial = PathBuf::from(partial);
    std::fs::write(&partial, text)?;
    std::fs::rename(&partial, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_survive_a_restart() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("bingux/desktop-items.json");
        let (store, problem) = Store::load(Some(path.clone()));
        assert_eq!(problem, None, "a missing file is no problem");
        assert!(store.cells("primary").is_empty());
        assert_eq!(
            store.place(
                "primary",
                &[("a.txt".to_owned(), (2, 3)), ("b".to_owned(), (0, 0))]
            ),
            None
        );
        let (again, problem) = Store::load(Some(path));
        assert_eq!(problem, None);
        assert_eq!(again.cells("primary").get("a.txt"), Some(&(2, 3)));
        assert_eq!(again.cells("primary").len(), 2);
        assert!(again.cells("DP-1").is_empty(), "each output keeps its own");
    }

    #[test]
    fn placing_a_file_again_moves_it_and_keeps_the_others() {
        let (store, _) = Store::load(None);
        store.place(
            "primary",
            &[("a".to_owned(), (0, 0)), ("b".to_owned(), (1, 0))],
        );
        store.place("primary", &[("a".to_owned(), (4, 4))]);
        let cells = store.cells("primary");
        assert_eq!(cells.get("a"), Some(&(4, 4)));
        assert_eq!(cells.get("b"), Some(&(1, 0)));
    }

    #[test]
    fn a_file_that_is_not_ours_is_no_places_and_is_said() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("state.json");
        std::fs::write(&path, "not json").unwrap();
        let (store, problem) = Store::load(Some(path));
        assert!(problem.is_some());
        assert!(store.cells("primary").is_empty());
    }

    #[test]
    fn the_state_folder_comes_from_xdg_state_home_else_home() {
        let env = |name: &str| match name {
            "XDG_STATE_HOME" => Some("/state".to_owned()),
            "HOME" => Some("/home/u".to_owned()),
            _ => None,
        };
        assert_eq!(
            default_path(&env),
            Some(PathBuf::from("/state/bingux/desktop-items.json"))
        );
        let home_only = |name: &str| (name == "HOME").then(|| "/home/u".to_owned());
        assert_eq!(
            default_path(&home_only),
            Some(PathBuf::from(
                "/home/u/.local/state/bingux/desktop-items.json"
            ))
        );
    }
}
