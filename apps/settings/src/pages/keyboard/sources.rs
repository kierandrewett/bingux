//! Gnoblin's input sources, read from and written to the Lua configuration.
//!
//! The list, its text editing and the catalogue of layouts are
//! `bingux_system::keyboard`, shared with the shell. This module holds what
//! is Settings': the words for each failure, the queue that keeps edits in the
//! order they were made, and asking Gnoblin to reload the file.

use std::sync::{Condvar, Mutex, PoisonError};

use crate::pages::gnoblin;
use bingux_system::keyboard::{self as keyboard, Problem};
use bingux_ui::prelude::tr;

pub use bingux_system::keyboard::{Edit, Source, SourcesConfig, catalog};

/// The sentence for a failure.
fn words(problem: Problem) -> String {
    match problem {
        Problem::Unsupported => tr!("settings-keyboard-err-unsupported"),
        Problem::Unreadable => tr!("settings-keyboard-err-unreadable"),
        Problem::Unwritable => tr!("settings-keyboard-err-unwritable"),
        Problem::Add => tr!("settings-keyboard-err-add"),
        Problem::Duplicate => tr!("settings-keyboard-err-duplicate"),
        Problem::Missing => tr!("settings-keyboard-err-missing"),
        Problem::Last => tr!("settings-keyboard-err-last"),
        Problem::First => tr!("settings-keyboard-err-first"),
        Problem::LastMove => tr!("settings-keyboard-err-last-move"),
    }
}

/// The input sources in the configuration file. Snapshot builds read the
/// fake list when `BINGUX_SETTINGS_FAKE_INPUT` is set.
pub fn read() -> Result<SourcesConfig, String> {
    if let Some(config) = fake_config() {
        return Ok(config);
    }
    let path = gnoblin::config_path().map_err(|e| e.0)?;
    keyboard::read_file(&path).map_err(words)
}

/// Edits take a turn in the order they were made on the UI thread, so the
/// writes cannot overtake one another when several run in the background.
#[derive(Clone, Copy)]
struct Turns {
    next: u64,
    running: u64,
}

static TURNS: Mutex<Turns> = Mutex::new(Turns {
    next: 0,
    running: 0,
});
static TURN_ADVANCED: Condvar = Condvar::new();

/// Takes the next turn. Call it on the UI thread, before the edit runs.
pub fn take_turn() -> u64 {
    let mut turns = TURNS.lock().unwrap_or_else(PoisonError::into_inner);
    let turn = turns.next;
    turns.next += 1;
    turn
}

/// Advances the turn queue when dropped, even if the edit panics.
struct Finish;

impl Drop for Finish {
    fn drop(&mut self) {
        let mut turns = TURNS.lock().unwrap_or_else(PoisonError::into_inner);
        turns.running += 1;
        TURN_ADVANCED.notify_all();
    }
}

/// Applies `edit` to the configuration file when it is `turn`, then asks
/// Gnoblin to reload it. The file is restored if Gnoblin rejects it.
pub fn apply(turn: u64, edit: Edit) -> Result<(), String> {
    {
        let mut turns = TURNS.lock().unwrap_or_else(PoisonError::into_inner);
        while turns.running != turn {
            turns = TURN_ADVANCED
                .wait(turns)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }
    let _finish = Finish;
    apply_now(edit)
}

fn apply_now(edit: Edit) -> Result<(), String> {
    let fake = fake_path();
    if fake.is_none() && fake_config().is_some() {
        return Ok(());
    }
    static WRITING: Mutex<()> = Mutex::new(());
    let _writing = WRITING.lock().unwrap_or_else(PoisonError::into_inner);
    let path = config_file()?;
    let Some(original) = keyboard::edit_file(&path, &edit).map_err(words)? else {
        return Ok(());
    };
    if fake.is_some() {
        // The fake file stands in for the configuration, so there is no Gnoblin to reload.
        return Ok(());
    }
    let real =
        std::fs::canonicalize(&path).map_or(path, |real| real.to_string_lossy().into_owned());
    reload(&real, &original)
}

/// Asks Gnoblin to reload the configuration. When the desktop is not running
/// there is nothing to reload, and the file is kept as written.
fn reload(path: &str, original: &str) -> Result<(), String> {
    match gnoblin::gnoblinctl(&["config", "reload"]) {
        Ok(_) => Ok(()),
        Err(e) if e.0 == gnoblin::not_running() => Ok(()),
        Err(e) => {
            let restored = keyboard::write_file(path, original).is_ok();
            if restored {
                let _ = gnoblin::gnoblinctl(&["config", "reload"]);
            }
            eprintln!("keyboard: the desktop did not accept the change: {}", e.0);
            Err(tr!("settings-keyboard-err-undone"))
        }
    }
}

/// The Lua file a snapshot build reads and edits in place of the live
/// configuration. `BINGUX_SETTINGS_FAKE_INPUT` names it when it ends in `.lua`.
#[cfg(feature = "snapshot")]
fn fake_path() -> Option<String> {
    let value = std::env::var("BINGUX_SETTINGS_FAKE_INPUT").ok()?;
    value.ends_with(".lua").then_some(value)
}

#[cfg(not(feature = "snapshot"))]
fn fake_path() -> Option<String> {
    None
}

/// The configuration file to edit: the snapshot fixture when one is set,
/// otherwise Gnoblin's active configuration.
fn config_file() -> Result<String, String> {
    if let Some(path) = fake_path() {
        return Ok(path);
    }
    gnoblin::config_path().map_err(|e| e.0)
}

#[cfg(feature = "snapshot")]
fn fake_config() -> Option<SourcesConfig> {
    if let Some(path) = fake_path() {
        return keyboard::read_file(&path).ok();
    }
    std::env::var_os("BINGUX_SETTINGS_FAKE_INPUT")?;
    let source = |id: &str| Source {
        kind: "xkb".to_string(),
        id: id.to_string(),
    };
    Some(SourcesConfig {
        sources: vec![source("us"), source("gb"), source("fr")],
        per_window: false,
    })
}

#[cfg(not(feature = "snapshot"))]
fn fake_config() -> Option<SourcesConfig> {
    None
}
