//! Bounded, read-only adapters for office documents, databases and media files.

use std::io::Read;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicI32, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use base64::Engine;
use rusqlite::types::ValueRef;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::limits::{check_file, which};
use super::text::{file_uri, float_text, head};
use super::{Failure, Outcome, fail};

pub const OFFICE_SUFFIXES: [&str; 10] = [
    ".doc", ".docx", ".odt", ".rtf", ".ppt", ".pptx", ".odp", ".xls", ".xlsx", ".ods",
];
pub const DATABASE_SUFFIXES: [&str; 4] = [".db", ".sqlite", ".sqlite3", ".db3"];
pub const MEDIA_SUFFIXES: [&str; 15] = [
    ".mp4", ".mkv", ".webm", ".mov", ".avi", ".m4v", ".mpeg", ".mpg", ".ogv", ".mp3", ".flac",
    ".ogg", ".wav", ".m4a", ".opus",
];

/// The process group of the converter or probe that runs now: a request that is replaced ends it with its whole group.
static TOOL_GROUP: AtomicI32 = AtomicI32::new(0);

extern "C" fn end_tool_group(signal: libc::c_int) {
    let group = TOOL_GROUP.load(Ordering::SeqCst);
    // SAFETY: kill and _exit are async-signal-safe.
    unsafe {
        if group > 0 {
            libc::kill(-group, libc::SIGKILL);
        }
        libc::_exit(128 + signal);
    }
}

/// Makes a one-shot preview process take its converter with it when it is told to stop.
pub fn guard_children() {
    // SAFETY: the handler only calls async-signal-safe functions and reads an atomic.
    unsafe {
        libc::signal(
            libc::SIGTERM,
            end_tool_group as extern "C" fn(libc::c_int) as libc::sighandler_t,
        );
    }
}

/// Runs a converter or probe in a process group of its own and returns what it wrote to standard output.
fn run_tool(command: &[&std::ffi::OsStr], timeout: Duration, capture: bool) -> Outcome<Vec<u8>> {
    let mut child = Command::new(command[0])
        .args(&command[1..])
        .stdout(if capture {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .map_err(|error| Failure::new(error.to_string()))?;
    let group = i32::try_from(child.id()).unwrap_or(0);
    TOOL_GROUP.store(group, Ordering::SeqCst);
    let mut stream = child.stdout.take();
    let reader = thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(stream) = stream.as_mut() {
            let _ = stream.read_to_end(&mut bytes);
        }
        bytes
    });
    let deadline = Instant::now() + timeout;
    let outcome = loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break Ok(()),
            Ok(Some(_)) => break fail("This file could not be read by its preview renderer."),
            Ok(None) if Instant::now() >= deadline => {
                break fail("This file took too long to prepare for preview.");
            }
            Ok(None) => thread::sleep(Duration::from_millis(10)),
            Err(error) => break Err(error.into()),
        }
    };
    // SAFETY: the group is the child's own; killing a finished one is harmless.
    unsafe { libc::kill(-group, libc::SIGKILL) };
    let _ = child.wait();
    TOOL_GROUP.store(0, Ordering::SeqCst);
    let output = reader.join().unwrap_or_default();
    outcome.map(|()| output)
}

fn cache_directory() -> PathBuf {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| Path::new(&home).join(".cache")))
        .unwrap_or_else(|| PathBuf::from(".cache"));
    base.join("bingux/document-previews")
}

const OFFICE_PROFILE: &str = r#"<?xml version="1.0"?><oor:items xmlns:oor="http://openoffice.org/2001/registry"><item oor:path="/org.openoffice.Office.Common/Security/Scripting"><prop oor:name="MacroSecurityLevel" oor:op="fuse"><value>3</value></prop></item><item oor:path="/org.openoffice.Office.Common/Load"><prop oor:name="UpdateLinks" oor:op="fuse"><value>0</value></prop></item></oor:items>"#;

/// The PDF a LibreOffice conversion of `path` made, converting it when there is none yet.
pub fn office_pdf(path: &Path) -> Outcome<PathBuf> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};
    check_file(path)?;
    let Some(executable) = which("libreoffice").or_else(|| which("soffice")) else {
        return fail("LibreOffice is needed to preview this document.");
    };
    let stat = std::fs::metadata(path)?;
    let identity = format!(
        "{}:{}:{}:{}:{}",
        path.display(),
        stat.ino(),
        stat.mtime_nsec() + stat.mtime() * 1_000_000_000,
        stat.ctime_nsec() + stat.ctime() * 1_000_000_000,
        stat.len()
    );
    let name: String = Sha256::digest(identity.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let cache = cache_directory();
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&cache)?;
    let result = cache.join(format!("{name}.pdf"));
    if result.is_file() {
        let _ = std::fs::File::options()
            .append(true)
            .open(&result)
            .and_then(|file| file.set_modified(std::time::SystemTime::now()));
        return Ok(result);
    }
    let work = tempfile::Builder::new()
        .prefix("convert-")
        .tempdir_in(&cache)?;
    let profile = work.path().join("profile");
    std::fs::create_dir_all(profile.join("user"))?;
    std::fs::write(
        profile.join("user/registrymodifications.xcu"),
        OFFICE_PROFILE,
    )?;
    // An isolated profile prevents joining or changing a running office session.
    let install = format!("-env:UserInstallation={}", file_uri(&profile));
    run_tool(
        &[
            executable.as_os_str(),
            install.as_ref(),
            "--headless".as_ref(),
            "--nologo".as_ref(),
            "--nodefault".as_ref(),
            "--norestore".as_ref(),
            "--convert-to".as_ref(),
            "pdf".as_ref(),
            "--outdir".as_ref(),
            work.path().as_os_str(),
            path.as_os_str(),
        ],
        Duration::from_secs(22),
        false,
    )?;
    let stem = path
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let converted = work.path().join(format!("{stem}.pdf"));
    if !converted.is_file() {
        return fail("This document could not be converted for preview.");
    }
    std::fs::rename(&converted, &result)?;
    drop(work);
    // Keep recently used conversions, bounded by count and total disk use.
    let mut kept: Vec<(std::time::SystemTime, u64, PathBuf)> = std::fs::read_dir(&cache)?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|entry| {
            entry
                .extension()
                .is_some_and(|extension| extension == "pdf")
        })
        .filter_map(|entry| {
            let stat = std::fs::metadata(&entry).ok()?;
            Some((stat.modified().ok()?, stat.len(), entry))
        })
        .collect();
    kept.sort_by_key(|entry| std::cmp::Reverse(entry.0));
    let mut used = 0;
    for (index, (_, size, entry)) in kept.iter().enumerate() {
        used += size;
        if index >= 16 || (used > 512 * 1024 * 1024 && *entry != result) {
            let _ = std::fs::remove_file(entry);
        }
    }
    Ok(result)
}

fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

fn cell(value: ValueRef<'_>) -> String {
    match value {
        ValueRef::Null => "NULL".to_owned(),
        ValueRef::Integer(number) => head(&number.to_string(), 512),
        ValueRef::Real(number) => head(&float_text(number), 512),
        ValueRef::Text(text) => head(&String::from_utf8_lossy(text), 512),
        ValueRef::Blob(bytes) => format!("[{} bytes]", bytes.len()),
    }
}

/// A table of an SQLite file, 100 rows from `offset`; `table` is the first table when it names none that exists.
pub fn database(path: &Path, table: Option<&str>, offset: i64) -> Outcome<Value> {
    check_file(path)?;
    let sql = |error: rusqlite::Error| Failure::new(error.to_string());
    let connection = rusqlite::Connection::open_with_flags(
        format!("{}?mode=ro", file_uri(path)),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_URI,
    )
    .map_err(sql)?;
    connection
        .busy_timeout(Duration::from_secs(1))
        .map_err(sql)?;
    connection
        .execute_batch("PRAGMA query_only=ON")
        .map_err(sql)?;
    let deadline = Instant::now() + Duration::from_secs(2);
    connection
        .progress_handler(1000, Some(move || Instant::now() > deadline))
        .map_err(sql)?;
    let tables: Vec<String> = connection
        .prepare("SELECT name FROM sqlite_schema WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name LIMIT 100")
        .map_err(sql)?
        .query_map([], |row| row.get(0))
        .map_err(sql)?
        .collect::<Result<_, _>>()
        .map_err(sql)?;
    let table = match table {
        Some(name) if tables.iter().any(|candidate| candidate == name) => name.to_owned(),
        _ => tables.first().cloned().unwrap_or_default(),
    };
    if table.is_empty() {
        return Ok(
            json!({"kind": "database", "tables": [], "table": "", "columns": [], "rows": [], "offset": 0, "hasMore": false}),
        );
    }
    let quoted_table = quoted(&table);
    let columns: Vec<String> = connection
        .prepare(&format!("PRAGMA table_info({quoted_table})"))
        .map_err(sql)?
        .query_map([], |row| row.get::<_, String>(1))
        .map_err(sql)?
        .take(50)
        .collect::<Result<_, _>>()
        .map_err(sql)?;
    let selection = columns
        .iter()
        .map(|name| quoted(name))
        .collect::<Vec<_>>()
        .join(",");
    let offset = offset.clamp(0, 1_000_000);
    let mut statement = connection
        .prepare(&format!(
            "SELECT {selection} FROM {quoted_table} LIMIT 101 OFFSET ?"
        ))
        .map_err(sql)?;
    let mut fetched = statement.query([offset]).map_err(sql)?;
    let mut rows: Vec<Vec<String>> = Vec::new();
    while let Some(row) = fetched.next().map_err(sql)? {
        rows.push(
            (0..columns.len())
                .map(|index| row.get_ref(index).map_or_else(|_| String::new(), cell))
                .collect(),
        );
    }
    let has_more = rows.len() > 100;
    rows.truncate(100);
    Ok(json!({
        "kind": "database",
        "tables": tables,
        "table": table,
        "columns": columns,
        "rows": rows,
        "offset": offset,
        "hasMore": has_more,
    }))
}

/// A film's or a song's duration, size and codec, from `ffprobe`.
pub fn media(path: &Path) -> Outcome<Value> {
    check_file(path)?;
    let Some(executable) = which("ffprobe") else {
        return fail("FFmpeg is needed to inspect this media file.");
    };
    let output = run_tool(
        &[
            executable.as_os_str(),
            "-v".as_ref(),
            "error".as_ref(),
            "-show_entries".as_ref(),
            "format=duration:stream=codec_type,codec_name,width,height".as_ref(),
            "-of".as_ref(),
            "json".as_ref(),
            path.as_os_str(),
        ],
        Duration::from_secs(5),
        true,
    )?;
    let data: Value = serde_json::from_slice(&output)?;
    let video = data["streams"].as_array().and_then(|streams| {
        streams
            .iter()
            .find(|stream| stream["codec_type"] == "video")
    });
    let duration = match &data["format"]["duration"] {
        Value::String(text) => text.parse().unwrap_or(0.0),
        Value::Number(number) => number.as_f64().unwrap_or(0.0),
        _ => 0.0,
    };
    Ok(json!({
        "kind": if video.is_some() { "video" } else { "audio" },
        "duration": duration,
        "width": video.and_then(|video| video["width"].as_i64()).unwrap_or(0),
        "height": video.and_then(|video| video["height"].as_i64()).unwrap_or(0),
        "codec": video.and_then(|video| video["codec_name"].as_str()).unwrap_or(""),
        "source": file_uri(path),
    }))
}

/// The first frame of a film as a PNG data URL, or an empty string when `ffmpeg` is not installed.
pub fn video_poster(path: &Path) -> Outcome<String> {
    check_file(path)?;
    let Some(executable) = which("ffmpeg") else {
        return Ok(String::new());
    };
    let pixels = run_tool(
        &[
            executable.as_os_str(),
            "-v".as_ref(),
            "error".as_ref(),
            "-i".as_ref(),
            path.as_os_str(),
            "-frames:v".as_ref(),
            "1".as_ref(),
            "-vf".as_ref(),
            "scale=1024:1024:force_original_aspect_ratio=decrease".as_ref(),
            "-f".as_ref(),
            "image2pipe".as_ref(),
            "-c:v".as_ref(),
            "png".as_ref(),
            "pipe:1".as_ref(),
        ],
        Duration::from_secs(5),
        true,
    )?;
    Ok(format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(pixels)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_database(directory: &Path) -> PathBuf {
        let path = directory.join("sample.sqlite");
        let connection = rusqlite::Connection::open(&path).expect("a database");
        connection
            .execute_batch(
                "CREATE TABLE b (id INTEGER, note TEXT, size REAL, blob BLOB);
                 CREATE TABLE a (name TEXT);
                 INSERT INTO a VALUES ('first'), (NULL);
                 INSERT INTO b VALUES (1, 'x', 2.0, x'0102');",
            )
            .expect("rows");
        for number in 0..120 {
            connection
                .execute("INSERT INTO b VALUES (?, 'row', 1.5, NULL)", [number + 2])
                .expect("row");
        }
        path
    }

    #[test]
    fn a_database_lists_its_tables_and_reads_a_page_of_rows() {
        let directory = tempfile::tempdir().expect("a directory");
        let path = sample_database(directory.path());
        let first = database(&path, None, 0).expect("the first table");
        assert_eq!(first["tables"], json!(["a", "b"]));
        assert_eq!(first["table"], "a");
        assert_eq!(first["rows"], json!([["first"], ["NULL"]]));
        assert_eq!(first["hasMore"], false);
        let page = database(&path, Some("b"), 0).expect("table b");
        assert_eq!(page["columns"], json!(["id", "note", "size", "blob"]));
        assert_eq!(page["rows"][0], json!(["1", "x", "2.0", "[2 bytes]"]));
        assert_eq!(page["rows"].as_array().map(Vec::len), Some(100));
        assert_eq!(page["hasMore"], true);
        let rest = database(&path, Some("b"), 100).expect("the rest");
        assert_eq!(rest["rows"].as_array().map(Vec::len), Some(21));
        assert_eq!(rest["hasMore"], false);
        // A name that is no table gives the first table.
        assert_eq!(
            database(&path, Some("nope"), 0).expect("fallback")["table"],
            "a"
        );
    }

    #[test]
    fn a_database_without_tables_is_empty() {
        let directory = tempfile::tempdir().expect("a directory");
        let path = directory.path().join("empty.db");
        rusqlite::Connection::open(&path)
            .expect("a database")
            .execute_batch("PRAGMA user_version=1")
            .expect("write");
        let empty = database(&path, None, 0).expect("an empty database");
        assert_eq!(empty["tables"], json!([]));
        assert_eq!(empty["table"], "");
    }

    #[test]
    fn a_table_name_with_a_quote_is_quoted() {
        assert_eq!(quoted("a\"b"), "\"a\"\"b\"");
    }
}
