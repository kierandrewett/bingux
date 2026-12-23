//! Making the thumbnails [`crate::thumbs`] looks up, with the desktop's thumbnailer programs.
//!
//! The freedesktop.org Thumbnail Managing Standard leaves the making to programs that a package installs as
//! `<data dir>/thumbnailers/<name>.thumbnailer`:
//!
//! ```ini
//! [Thumbnailer Entry]
//! TryExec=gdk-pixbuf-thumbnailer
//! Exec=gdk-pixbuf-thumbnailer -s %s %u %o
//! MimeType=image/png;image/jpeg;
//! ```
//!
//! [`Thumbnailers`] reads those entries, runs the one that claims a file's type under a time limit and puts the picture in the
//! cache where every other program looks for it: `$XDG_CACHE_HOME/thumbnails/large/<md5 of the URI>.png` with the `Thumb::URI`
//! and `Thumb::MTime` text chunks. A file no thumbnailer can read leaves a small record in `fail/bingux-files`, so nobody asks
//! the same program again until the file changes.
//!
//! A call blocks for as long as the program runs, so it belongs on a worker thread.

use std::collections::HashSet;
use std::ffi::OsString;
use std::fs;
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::location::file_uri;
use crate::thumbs::{Bucket, cache_root, is_failed_in, lookup_in, thumbnail_name};

/// What a thumbnailer is given as `%s` and where its picture goes: the `large` class.
pub const BUCKET: Bucket = Bucket::Large;

/// How much CPU time a thumbnailer may use before it is stopped. The clock is the program's own CPU time, not the wall clock: on a
/// machine that is compiling something, or reading a cold disk, a thumbnailer that needs a tenth of a second of work takes
/// many seconds to finish, and stopping it then recorded a failure for a file that was fine (the card never got its picture).
/// A program that sleeps or waits on something that never comes is stopped by [`WALL_FACTOR`] times this on the wall clock.
pub const TIMEOUT: Duration = Duration::from_secs(5);

/// How many times [`TIMEOUT`] a thumbnailer may take on the wall clock, whatever it did with the time.
pub const WALL_FACTOR: u32 = 6;

/// The unit of the CPU times `/proc/<pid>/stat` reports (`USER_HZ`: fixed by the kernel's interface at 100 a second).
const USER_HZ: u64 = 100;

/// The folder of `fail` records this module writes.
const FAIL_FOLDER: &str = "bingux-files";

/// Why no thumbnail was made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    /// No thumbnailer claims the type, or the cache has no place: nothing was tried.
    Unsupported,
    /// A thumbnailer ran and gave nothing usable (it failed, wrote no PNG or used more time than [`TIMEOUT`] allows). The failure is
    /// recorded.
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Program {
    /// The command line with its `%` codes, one word each.
    exec: Vec<String>,
    mimes: Vec<String>,
    /// `TryExec`: the program is used only when this resolves to an executable.
    try_exec: Option<String>,
}

/// The thumbnailer entries of a system.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Thumbnailers {
    programs: Vec<Program>,
}

/// The directories the entries are in: `$XDG_DATA_HOME/thumbnailers` then each of `$XDG_DATA_DIRS`.
fn data_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    match std::env::var_os("XDG_DATA_HOME") {
        Some(home) if Path::new(&home).is_absolute() => dirs.push(PathBuf::from(home)),
        _ => {
            if let Some(home) = std::env::var_os("HOME").filter(|home| !home.is_empty()) {
                dirs.push(PathBuf::from(home).join(".local/share"));
            }
        }
    }
    let system = std::env::var_os("XDG_DATA_DIRS")
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| OsString::from("/usr/local/share:/usr/share"));
    dirs.extend(std::env::split_paths(&system).filter(|dir| dir.is_absolute()));
    dirs.into_iter()
        .map(|dir| dir.join("thumbnailers"))
        .collect()
}

/// The words of an `Exec` value: separated by spaces, with `"…"` quoting and `\` escapes inside quotes.
fn split_exec(value: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut started = false;
    let mut quoted = false;
    let mut characters = value.chars();
    while let Some(character) = characters.next() {
        match character {
            '"' => {
                quoted = !quoted;
                started = true;
            }
            '\\' if quoted => {
                if let Some(next) = characters.next() {
                    word.push(next);
                }
            }
            ' ' | '\t' if !quoted => {
                if started {
                    words.push(std::mem::take(&mut word));
                    started = false;
                }
            }
            other => {
                word.push(other);
                started = true;
            }
        }
    }
    if started {
        words.push(word);
    }
    words
}

/// An entry's `Exec`, `MimeType` and `TryExec`, or `None` when it has no command or no type.
fn parse(text: &str) -> Option<Program> {
    let mut in_entry = false;
    let (mut exec, mut mimes, mut try_exec) = (None, Vec::new(), None);
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            in_entry = line == "[Thumbnailer Entry]";
        } else if in_entry && let Some((key, value)) = line.split_once('=') {
            match key.trim() {
                "Exec" => exec = Some(split_exec(value.trim())),
                "TryExec" => try_exec = Some(value.trim().to_owned()),
                "MimeType" => {
                    mimes = value
                        .split(';')
                        .map(str::trim)
                        .filter(|mime| !mime.is_empty())
                        .map(str::to_owned)
                        .collect();
                }
                _ => {}
            }
        }
    }
    let exec = exec.filter(|words| !words.is_empty())?;
    (!mimes.is_empty()).then_some(Program {
        exec,
        mimes,
        try_exec,
    })
}

/// Whether `name` is an executable: a path as it is, a bare name in `$PATH`.
fn runnable(name: &str) -> bool {
    use std::os::unix::fs::PermissionsExt;
    let executable = |path: &Path| {
        fs::metadata(path)
            .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
    };
    if name.contains('/') {
        return executable(Path::new(name));
    }
    std::env::var_os("PATH")
        .is_some_and(|paths| std::env::split_paths(&paths).any(|dir| executable(&dir.join(name))))
}

impl Thumbnailers {
    /// The entries of this system. The first file of a name wins, so a user's entry replaces the system's.
    pub fn load() -> Self {
        Self::from_dirs(&data_dirs())
    }

    /// The entries in `dirs`, searched in order.
    pub fn from_dirs(dirs: &[PathBuf]) -> Self {
        let mut seen = HashSet::new();
        let mut programs = Vec::new();
        for dir in dirs {
            let Ok(entries) = fs::read_dir(dir) else {
                continue;
            };
            let mut files: Vec<PathBuf> = entries
                .flatten()
                .map(|entry| entry.path())
                .filter(|path| path.extension().is_some_and(|ext| ext == "thumbnailer"))
                .collect();
            files.sort();
            for file in files {
                let Some(name) = file.file_name().map(ToOwned::to_owned) else {
                    continue;
                };
                if !seen.insert(name) {
                    continue;
                }
                if let Some(program) = fs::read_to_string(&file).ok().as_deref().and_then(parse) {
                    programs.push(program);
                }
            }
        }
        Self { programs }
    }

    fn program_for(&self, mime: &str) -> Option<&Program> {
        self.programs.iter().find(|program| {
            program.mimes.iter().any(|claimed| claimed == mime)
                && program.try_exec.as_deref().is_none_or(runnable)
        })
    }

    /// Whether some thumbnailer claims files of type `mime`.
    pub fn can_thumbnail(&self, mime: &str) -> bool {
        self.program_for(mime).is_some()
    }

    /// Makes the thumbnail of the file at `path` (of type `mime`, last changed at `modified`) and returns where it is in the
    /// cache. The cache is looked in first by the caller ([`crate::thumbs::lookup`]); this always runs the program.
    ///
    /// # Errors
    ///
    /// [`Failure::Unsupported`] when nothing was tried, [`Failure::Failed`] when a program ran and made nothing.
    pub fn generate(
        &self,
        path: &Path,
        mime: &str,
        modified: SystemTime,
        timeout: Duration,
    ) -> Result<PathBuf, Failure> {
        let root = cache_root().ok_or(Failure::Unsupported)?;
        self.generate_in(&root, path, mime, modified, timeout)
    }

    /// The thumbnail of the file at `path`, made when there is none: the cache first, nothing for a file that is not a regular
    /// file or that a thumbnailer already failed on, otherwise the program of its type. `None` when the file has no thumbnail.
    pub fn picture(&self, path: &Path, timeout: Duration) -> Option<PathBuf> {
        self.picture_in(&cache_root()?, path, timeout)
    }

    fn picture_in(&self, root: &Path, path: &Path, timeout: Duration) -> Option<PathBuf> {
        let meta = fs::metadata(path).ok().filter(fs::Metadata::is_file)?;
        let modified = meta.modified().ok()?;
        if let Some(made) = lookup_in(root, path, Some(modified), BUCKET) {
            return Some(made);
        }
        if is_failed_in(root, path, Some(modified)) {
            return None;
        }
        let name = path.file_name()?.to_string_lossy();
        self.generate_in(
            root,
            path,
            crate::mime::for_name(&name).mime,
            modified,
            timeout,
        )
        .ok()
    }

    fn generate_in(
        &self,
        root: &Path,
        path: &Path,
        mime: &str,
        modified: SystemTime,
        timeout: Duration,
    ) -> Result<PathBuf, Failure> {
        let program = self.program_for(mime).ok_or(Failure::Unsupported)?;
        let seconds = modified
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_secs());
        let uri = file_uri(path);
        let name = thumbnail_name(&uri);
        let folder = root.join(BUCKET.folder());
        make_private_dir(&folder).map_err(|_| Failure::Unsupported)?;
        let scratch = folder.join(format!(".bingux-{}-{name}", std::process::id()));
        let made = run(program, path, &uri, &scratch, timeout)
            .and_then(|()| fs::read(&scratch).map_err(drop))
            .and_then(|bytes| with_text(&bytes, &uri, seconds).ok_or(()));
        let _ = fs::remove_file(&scratch);
        let Ok(png) = made else {
            let _ = record_failure(root, &name, &uri, seconds);
            return Err(Failure::Failed);
        };
        let target = folder.join(&name);
        write_private(&scratch, &png)
            .and_then(|()| fs::rename(&scratch, &target))
            .map_err(|_| {
                let _ = fs::remove_file(&scratch);
                Failure::Unsupported
            })?;
        Ok(target)
    }
}

/// The CPU time a process has used, its own and that of the children it has waited for; zero when it cannot be read.
fn cpu_time(pid: u32) -> Duration {
    let Ok(stat) = fs::read_to_string(format!("/proc/{pid}/stat")) else {
        return Duration::ZERO;
    };
    // The fields after the command name, which is in parentheses and may hold anything: state is the first, then
    // `utime`, `stime`, `cutime` and `cstime` are the 12th to the 15th.
    let Some((_, rest)) = stat.rsplit_once(')') else {
        return Duration::ZERO;
    };
    let ticks: u64 = rest
        .split_whitespace()
        .skip(11)
        .take(4)
        .filter_map(|field| field.parse::<u64>().ok())
        .sum();
    Duration::from_millis(ticks * 1000 / USER_HZ)
}

/// Runs `program` on `input` to write a PNG at `output`, and ends it when it has used `timeout` of CPU time or run for
/// [`WALL_FACTOR`] times that on the wall clock.
fn run(
    program: &Program,
    input: &Path,
    uri: &str,
    output: &Path,
    timeout: Duration,
) -> Result<(), ()> {
    let mut words = program
        .exec
        .iter()
        .map(|word| expand(word, input, uri, output));
    let executable = words.next().ok_or(())?;
    let mut child = Command::new(executable)
        .args(words)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(drop)?;
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.success().then_some(()).ok_or(()),
            Ok(None)
                if cpu_time(child.id()) < timeout && started.elapsed() < timeout * WALL_FACTOR =>
            {
                std::thread::sleep(Duration::from_millis(10))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(());
            }
        }
    }
}

/// A word of the command line with the standard's codes filled in: `%i` the file, `%u` its URI, `%o` the output file, `%s`
/// the size, `%%` a percent sign.
fn expand(word: &str, input: &Path, uri: &str, output: &Path) -> OsString {
    let mut result = OsString::new();
    let mut text = String::new();
    let mut characters = word.chars();
    let flush = |result: &mut OsString, text: &mut String| result.push(std::mem::take(text));
    while let Some(character) = characters.next() {
        if character != '%' {
            text.push(character);
            continue;
        }
        match characters.next() {
            Some('i') => {
                flush(&mut result, &mut text);
                result.push(input);
            }
            Some('o') => {
                flush(&mut result, &mut text);
                result.push(output);
            }
            Some('u') => text.push_str(uri),
            Some('s') => text.push_str(&BUCKET.px().to_string()),
            Some('%') => text.push('%'),
            Some(other) => {
                text.push('%');
                text.push(other);
            }
            None => text.push('%'),
        }
    }
    flush(&mut result, &mut text);
    result
}

fn make_private_dir(dir: &Path) -> std::io::Result<()> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
}

fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?;
    file.write_all(bytes)
}

/// Leaves the record of a failure where [`crate::thumbs::is_failed`] reads it.
fn record_failure(root: &Path, name: &str, uri: &str, seconds: u64) -> std::io::Result<()> {
    let folder = root.join("fail").join(FAIL_FOLDER);
    make_private_dir(&folder)?;
    let png = with_text(&blank_png(), uri, seconds).unwrap_or_default();
    write_private(&folder.join(name), &png)
}

// ---- PNG ------------------------------------------------------------------------------------------------------------

const SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];

/// The CRC-32 of the PNG standard (the polynomial of zlib), over `parts` in order.
fn crc32(parts: &[&[u8]]) -> u32 {
    const TABLE: [u32; 256] = {
        let mut table = [0u32; 256];
        let mut index = 0;
        while index < 256 {
            let mut value = index as u32;
            let mut bit = 0;
            while bit < 8 {
                value = if value & 1 == 1 {
                    0xedb8_8320 ^ (value >> 1)
                } else {
                    value >> 1
                };
                bit += 1;
            }
            table[index] = value;
            index += 1;
        }
        table
    };
    let mut crc = !0u32;
    for part in parts {
        for byte in *part {
            crc = TABLE[((crc ^ u32::from(*byte)) & 0xff) as usize] ^ (crc >> 8);
        }
    }
    !crc
}

fn push_chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    out.extend_from_slice(&crc32(&[kind, data]).to_be_bytes());
}

/// `png` with the `Thumb::URI` and `Thumb::MTime` chunks of the standard put right after its header, or `None` when it is not
/// a PNG.
fn with_text(png: &[u8], uri: &str, seconds: u64) -> Option<Vec<u8>> {
    let rest = png.strip_prefix(&SIGNATURE)?;
    // The header chunk is first and 13 bytes long: length, type, data and checksum make 25.
    let header = rest.get(..25).filter(|chunk| &chunk[4..8] == b"IHDR")?;
    let mut out = Vec::with_capacity(png.len() + uri.len() + 64);
    out.extend_from_slice(&SIGNATURE);
    out.extend_from_slice(header);
    for (key, value) in [
        ("Thumb::URI", uri.to_owned()),
        ("Thumb::MTime", seconds.to_string()),
    ] {
        let mut data = key.as_bytes().to_vec();
        data.push(0);
        data.extend_from_slice(value.as_bytes());
        push_chunk(&mut out, b"tEXt", &data);
    }
    out.extend_from_slice(&rest[25..]);
    Some(out)
}

/// A one-pixel transparent PNG: the body of a failure record.
fn blank_png() -> Vec<u8> {
    let mut out = SIGNATURE.to_vec();
    // 1 x 1, 8 bits, RGBA.
    push_chunk(&mut out, b"IHDR", &[0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0]);
    // A zlib stream of one stored block: the filter byte and four zero samples, then the Adler-32 of those five bytes.
    let adler = {
        let (mut a, mut b) = (1u32, 0u32);
        for byte in [0u8; 5] {
            a = (a + u32::from(byte)) % 65_521;
            b = (b + a) % 65_521;
        }
        (b << 16) | a
    };
    let mut data = vec![0x78, 0x01, 0x01, 0x05, 0x00, 0xfa, 0xff, 0, 0, 0, 0, 0];
    data.extend_from_slice(&adler.to_be_bytes());
    push_chunk(&mut out, b"IDAT", &data);
    push_chunk(&mut out, b"IEND", &[]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir()
                .join(format!("bingux-thumbnailer-{tag}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).expect("a scratch directory");
            Self(dir)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// A thumbnailer entry whose command is `script`, run by `sh`, claiming `image/png`.
    fn thumbnailers(scratch: &Scratch, script: &str) -> Thumbnailers {
        let dir = scratch.0.join("data/thumbnailers");
        fs::create_dir_all(&dir).expect("the entries' directory");
        let program = scratch.0.join("make.sh");
        fs::write(&program, script).expect("the program");
        fs::write(
            dir.join("fake.thumbnailer"),
            format!(
                "[Thumbnailer Entry]\nTryExec=/bin/sh\nExec=/bin/sh \"{}\" %i %o %s %u\nMimeType=image/png;text/x-fake;\n",
                program.display()
            ),
        )
        .expect("the entry");
        Thumbnailers::from_dirs(&[dir])
    }

    fn source(scratch: &Scratch) -> (PathBuf, SystemTime) {
        let path = scratch.0.join("photo.png");
        fs::write(&path, b"not really a picture").expect("the original");
        let modified = fs::metadata(&path)
            .and_then(|meta| meta.modified())
            .expect("a time");
        (path, modified)
    }

    #[test]
    fn the_exec_line_is_split_like_a_desktop_entry() {
        assert_eq!(
            split_exec(r#"/usr/bin/tool --size "%s" "a \"b\" c" %i"#),
            ["/usr/bin/tool", "--size", "%s", "a \"b\" c", "%i"]
        );
        assert_eq!(split_exec("  one   two "), ["one", "two"]);
        assert_eq!(split_exec(r#"x """#), ["x", ""]);
    }

    #[test]
    fn an_entry_needs_a_command_and_a_type() {
        let program =
            parse("[Thumbnailer Entry]\nExec=thumb %i %o\nMimeType=a/b;c/d;\n").expect("an entry");
        assert_eq!(program.mimes, ["a/b", "c/d"]);
        assert_eq!(program.exec, ["thumb", "%i", "%o"]);
        assert!(
            parse("[Thumbnailer Entry]\nExec=thumb\n").is_none(),
            "no type"
        );
        assert!(
            parse("[Thumbnailer Entry]\nMimeType=a/b;\n").is_none(),
            "no command"
        );
        assert!(
            parse("[Other]\nExec=thumb\nMimeType=a/b;\n").is_none(),
            "wrong group"
        );
    }

    #[test]
    fn the_first_entry_of_a_name_wins_and_a_missing_try_exec_hides_an_entry() {
        let scratch = Scratch::new("order");
        let (user, system) = (scratch.0.join("user"), scratch.0.join("system"));
        for dir in [&user, &system] {
            fs::create_dir_all(dir).expect("a directory");
        }
        fs::write(
            user.join("a.thumbnailer"),
            "[Thumbnailer Entry]\nExec=/bin/true\nMimeType=u/u;\n",
        )
        .expect("write");
        fs::write(
            system.join("a.thumbnailer"),
            "[Thumbnailer Entry]\nExec=/bin/true\nMimeType=s/s;\n",
        )
        .expect("write");
        fs::write(
            system.join("b.thumbnailer"),
            "[Thumbnailer Entry]\nTryExec=/no/such/program\nExec=/bin/true\nMimeType=t/t;\n",
        )
        .expect("write");
        let found = Thumbnailers::from_dirs(&[user, system]);
        assert!(found.can_thumbnail("u/u"));
        assert!(
            !found.can_thumbnail("s/s"),
            "the user's entry replaced the system's"
        );
        assert!(!found.can_thumbnail("t/t"), "its program is not there");
    }

    #[test]
    fn a_made_thumbnail_is_in_the_cache_with_its_chunks_and_found_by_the_lookup() {
        let scratch = Scratch::new("made");
        let (path, modified) = source(&scratch);
        // The program writes a bare PNG to %o, as thumbnailers do, and says what it was given.
        let script = format!(
            "printf '%s %s %s' \"$3\" \"$4\" \"$1\" > '{}'\ncp '{}' \"$2\"\n",
            scratch.0.join("args").display(),
            scratch.0.join("bare.png").display()
        );
        fs::write(scratch.0.join("bare.png"), blank_png()).expect("a picture");
        let tools = thumbnailers(&scratch, &script);
        let root = scratch.0.join("cache");
        let made = tools
            .generate_in(&root, &path, "image/png", modified, Duration::from_secs(10))
            .expect("a thumbnail");
        assert_eq!(
            made,
            root.join("large").join(thumbnail_name(&file_uri(&path)))
        );
        assert_eq!(
            lookup_in(&root, &path, Some(modified), Bucket::Large),
            Some(made.clone()),
            "the cache lookup of every other program finds it"
        );
        let args = fs::read_to_string(scratch.0.join("args")).expect("the arguments");
        assert_eq!(
            args,
            format!("256 {} {}", file_uri(&path), path.display()),
            "%s, %u and %i"
        );
        let bytes = fs::read(&made).expect("the file");
        assert!(bytes.windows(10).any(|window| window == b"Thumb::URI"));
        let mode = std::os::unix::fs::PermissionsExt::mode(
            &fs::metadata(&made).expect("meta").permissions(),
        );
        assert_eq!(mode & 0o777, 0o600);
        let scraps: Vec<_> = fs::read_dir(root.join("large"))
            .expect("the folder")
            .flatten()
            .filter(|entry| entry.file_name().to_string_lossy().starts_with('.'))
            .collect();
        assert!(scraps.is_empty(), "no scratch file is left: {scraps:?}");
    }

    #[test]
    fn a_program_that_fails_leaves_a_record_so_nobody_asks_again() {
        let scratch = Scratch::new("failed");
        let (path, modified) = source(&scratch);
        let tools = thumbnailers(&scratch, "exit 3\n");
        let root = scratch.0.join("cache");
        assert_eq!(
            tools.generate_in(&root, &path, "image/png", modified, Duration::from_secs(10)),
            Err(Failure::Failed)
        );
        assert!(is_failed_in(&root, &path, Some(modified)));
        assert!(
            !root
                .join("large")
                .join(thumbnail_name(&file_uri(&path)))
                .exists()
        );
    }

    #[test]
    fn output_that_is_not_a_png_is_a_failure() {
        let scratch = Scratch::new("junk");
        let (path, modified) = source(&scratch);
        let tools = thumbnailers(&scratch, "echo junk > \"$2\"\n");
        let root = scratch.0.join("cache");
        assert_eq!(
            tools.generate_in(&root, &path, "image/png", modified, Duration::from_secs(10)),
            Err(Failure::Failed)
        );
    }

    #[test]
    fn a_program_that_runs_too_long_is_stopped() {
        let scratch = Scratch::new("slow");
        let (path, modified) = source(&scratch);
        let tools = thumbnailers(&scratch, "exec sleep 30\n");
        let root = scratch.0.join("cache");
        let started = Instant::now();
        assert_eq!(
            tools.generate_in(
                &root,
                &path,
                "image/png",
                modified,
                Duration::from_millis(150)
            ),
            Err(Failure::Failed)
        );
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "it was killed, not waited for"
        );
        assert!(is_failed_in(&root, &path, Some(modified)));
    }

    /// A thumbnailer on a busy machine is slow on the wall clock and cheap in CPU time: the limit must not fail it.
    #[test]
    fn a_program_that_is_slow_but_uses_no_cpu_time_is_not_stopped_by_the_clock() {
        let scratch = Scratch::new("waiting");
        let (path, modified) = source(&scratch);
        fs::write(scratch.0.join("bare.png"), blank_png()).expect("a picture");
        let script = format!(
            "sleep 0.6\ncp '{}' \"$2\"\n",
            scratch.0.join("bare.png").display()
        );
        let tools = thumbnailers(&scratch, &script);
        let root = scratch.0.join("cache");
        // 0.6 s of waiting is longer than the 0.2 s of CPU time the program is allowed, and shorter than the wall clock's limit.
        let made = tools.generate_in(
            &root,
            &path,
            "image/png",
            modified,
            Duration::from_millis(200),
        );
        assert!(
            made.is_ok(),
            "a slow program that did the work is not a failure: {made:?}"
        );
        assert!(
            !is_failed_in(&root, &path, Some(modified)),
            "and no failure is recorded"
        );
    }

    #[test]
    fn a_program_that_uses_its_cpu_time_is_stopped() {
        let scratch = Scratch::new("burning");
        let (path, modified) = source(&scratch);
        let tools = thumbnailers(&scratch, "while :; do :; done\n");
        let root = scratch.0.join("cache");
        assert_eq!(
            tools.generate_in(
                &root,
                &path,
                "image/png",
                modified,
                Duration::from_millis(200)
            ),
            Err(Failure::Failed)
        );
        assert!(is_failed_in(&root, &path, Some(modified)));
    }

    #[test]
    fn a_type_no_program_claims_is_not_tried() {
        let scratch = Scratch::new("none");
        let (path, modified) = source(&scratch);
        let tools = thumbnailers(&scratch, "exit 0\n");
        let root = scratch.0.join("cache");
        assert!(!tools.can_thumbnail("video/mp4"));
        assert_eq!(
            tools.generate_in(&root, &path, "video/mp4", modified, Duration::from_secs(1)),
            Err(Failure::Unsupported)
        );
        assert!(!root.exists(), "nothing was written");
    }

    #[test]
    fn a_picture_comes_from_the_cache_then_from_a_program_and_not_again_after_a_failure() {
        let scratch = Scratch::new("picture");
        let (path, modified) = source(&scratch);
        let counted = scratch.0.join("runs");
        let script = format!(
            "echo x >> '{}'\ncp '{}' \"$2\"\n",
            counted.display(),
            scratch.0.join("bare.png").display()
        );
        fs::write(scratch.0.join("bare.png"), blank_png()).expect("a picture");
        let tools = thumbnailers(&scratch, &script);
        let root = scratch.0.join("cache");
        let first = tools
            .picture_in(&root, &path, Duration::from_secs(10))
            .expect("made");
        let again = tools
            .picture_in(&root, &path, Duration::from_secs(10))
            .expect("found");
        assert_eq!(first, again);
        assert_eq!(
            fs::read_to_string(&counted).expect("runs").lines().count(),
            1,
            "the second ask read the cache"
        );
        // A folder, and a file that is gone, have none.
        assert_eq!(
            tools.picture_in(&root, &scratch.0, Duration::from_secs(1)),
            None
        );
        assert_eq!(
            tools.picture_in(&root, &scratch.0.join("gone.png"), Duration::from_secs(1)),
            None
        );
        // A failure is remembered: the program is not run for the same file again.
        let (broken, _) = {
            let path = scratch.0.join("broken.png");
            fs::write(&path, b"x").expect("a file");
            (path, ())
        };
        let failing = thumbnailers(
            &scratch,
            &format!("echo x >> '{}'\nexit 1\n", counted.display()),
        );
        assert_eq!(
            failing.picture_in(&root, &broken, Duration::from_secs(10)),
            None
        );
        assert_eq!(
            failing.picture_in(&root, &broken, Duration::from_secs(10)),
            None
        );
        assert_eq!(
            fs::read_to_string(&counted).expect("runs").lines().count(),
            2,
            "one run for the failure, not two"
        );
        let _ = modified;
    }

    #[test]
    fn the_chunk_checksum_and_the_blank_picture_are_the_standard_ones() {
        // The CRC-32 check value, and the IEND chunk every PNG ends with.
        assert_eq!(crc32(&[b"123456789"]), 0xcbf4_3926);
        let mut iend = Vec::new();
        push_chunk(&mut iend, b"IEND", &[]);
        assert_eq!(
            iend,
            [0, 0, 0, 0, b'I', b'E', b'N', b'D', 0xae, 0x42, 0x60, 0x82]
        );
        let blank = blank_png();
        assert!(blank.starts_with(&SIGNATURE));
        assert!(with_text(b"GIF89a", "file:///x", 1).is_none());
    }
}
