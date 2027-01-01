//! Which files may be previewed: a readable regular file below the size the user's preferences allow.

use std::fs::Metadata;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::Value;

use super::{Outcome, fail};
use crate::process::{Ran, run_with_timeout};

pub const MAX_FILE_BYTES: u64 = 20_000_000;

/// The program on `PATH` called `name`.
pub fn which(name: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|directory| directory.join(name))
        .find(|candidate| candidate.is_file())
}

/// The `previews` section of the user's preferences, read through `bingux-config`, which owns the schema.
///
/// Any failure (missing binary, invalid file, timeout) gives no preferences, so previews keep working with the hard cap.
fn preferences() -> serde_json::Map<String, Value> {
    let executable = std::env::var_os("BINGUX_CONFIG_BIN")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .or_else(|| which("bingux-config"));
    let Some(executable) = executable else {
        return serde_json::Map::new();
    };
    let Ok(Ran::Finished { stdout, .. }) = run_with_timeout(
        &[executable.as_os_str(), std::ffi::OsStr::new("dump")],
        Duration::from_secs(5),
    ) else {
        return serde_json::Map::new();
    };
    let Ok(Value::Object(data)) = serde_json::from_slice::<Value>(&stdout) else {
        return serde_json::Map::new();
    };
    if data.contains_key("error") {
        return serde_json::Map::new();
    }
    match data.get("data").and_then(|data| data.get("previews")) {
        Some(Value::Object(previews)) => previews.clone(),
        _ => serde_json::Map::new(),
    }
}

/// The file's metadata when it may be previewed.
pub fn check_file(path: &Path) -> Outcome<Metadata> {
    let stat = match std::fs::metadata(path) {
        Ok(stat) if path.is_absolute() && stat.is_file() => stat,
        _ => return fail("This file is no longer available."),
    };
    let preferences = preferences();
    if preferences.get("enabled") == Some(&Value::Bool(false)) {
        return fail("File previews are disabled.");
    }
    let mut limit = MAX_FILE_BYTES;
    if let Some(megabytes) = preferences.get("maxMegabytes").and_then(Value::as_i64) {
        limit = limit.min(
            u64::try_from(megabytes.max(1))
                .unwrap_or(1)
                .saturating_mul(1_000_000),
        );
    }
    if stat.len() > limit {
        return fail(format!(
            "This file is too large to preview ({} MB limit).",
            limit / 1_000_000
        ));
    }
    Ok(stat)
}
