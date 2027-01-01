//! `bingux-helper preview-document`: the one-shot modes on real files, and the persistent worker over its pipes.

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::Duration;

use base64::Engine;
use serde_json::{Value, json};
use tempfile::TempDir;

/// A PDF with one 200 by 100 point page and no index: the reader rebuilds it.
const PDF: &str = "%PDF-1.4\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n2 0 obj<</Type/Pages/Kids[3 0 R]/Count 1>>endobj\n3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 100]>>endobj\ntrailer<</Root 1 0 R/Size 4>>\n%%EOF\n";
const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";

struct Fixture {
    root: TempDir,
}

impl Fixture {
    fn new() -> Self {
        Self {
            root: tempfile::tempdir().expect("a temporary directory"),
        }
    }

    fn file(&self, name: &str, content: &[u8]) -> String {
        let path = self.root.path().join(name);
        fs::write(&path, content).expect("a file");
        path.to_string_lossy().into_owned()
    }

    fn command(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_bingux-helper"));
        command
            .arg("preview-document")
            .env("XDG_CACHE_HOME", self.root.path().join("cache"))
            .env("BINGUX_CONFIG_BIN", "/nonexistent/bingux-config");
        command
    }

    fn one_shot(&self, arguments: &[&str]) -> Value {
        let output = self
            .command()
            .args(arguments)
            .output()
            .expect("the helper runs");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice(&output.stdout).unwrap_or_else(|error| {
            panic!("{error}: {:?}", String::from_utf8_lossy(&output.stdout))
        })
    }

    /// A `bingux-config` that prints `previews` as the user's preferences.
    fn preferences(&self, previews: &Value) -> PathBuf {
        let path = self.root.path().join("bingux-config");
        fs::write(
            &path,
            format!(
                "#!/bin/sh\necho '{}'\n",
                json!({"data": {"previews": previews}})
            ),
        )
        .expect("script");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("mode");
        path
    }
}

fn error_of(answer: &Value) -> &str {
    answer["error"]
        .as_str()
        .unwrap_or_else(|| panic!("no error in {answer}"))
}

#[test]
fn a_text_file_reads_as_text_with_its_facts() {
    let fixture = Fixture::new();
    let path = fixture.file("notes.txt", b"hello\nworld\n");
    let info = fixture.one_shot(&["info", &path]);
    assert_eq!(info["kind"], "text");
    assert_eq!(info["format"], "plain");
    assert_eq!(info["text"], "hello\nworld\n");
    assert_eq!(info["truncated"], false);
    assert_eq!(info["file"]["sizeBytes"], 12);
    assert!(
        info["file"]["modified"]
            .as_str()
            .is_some_and(|date| date.ends_with("+00:00")),
        "{info}"
    );
    assert!(
        info["file"]["type"]
            .as_str()
            .is_some_and(|kind| !kind.is_empty())
    );
}

#[test]
fn markdown_loses_its_frontmatter_and_json_is_indented() {
    let fixture = Fixture::new();
    let note = fixture.file(
        "n.md",
        b"---\ntitle: Plan\ntags: [a, b]\n---\n# Heading\n\n* one\n",
    );
    let info = fixture.one_shot(&["info", &note]);
    assert_eq!(info["format"], "markdown");
    assert_eq!(
        info["frontmatter"],
        json!({"title": "Plan", "tags": "a, b"})
    );
    assert_eq!(info["text"], "# Heading\n\n* one\n");
    assert!(
        info["renderedText"]
            .as_str()
            .unwrap_or_default()
            .contains("<h1>Heading</h1>"),
        "{info}"
    );
    let data = fixture.file("d.json", br#"{"b":[1,2],"a":{"x":null}}"#);
    let info = fixture.one_shot(&["info", &data]);
    assert_eq!(
        info["text"],
        "{\n  \"b\": [\n    1,\n    2\n  ],\n  \"a\": {\n    \"x\": null\n  }\n}"
    );
}

#[test]
fn a_file_that_cannot_be_previewed_says_why() {
    let fixture = Fixture::new();
    let binary = fixture.file("blob.txt", b"abc\0def");
    assert_eq!(
        error_of(&fixture.one_shot(&["info", &binary])),
        "No text preview is available for this file."
    );
    let unknown = fixture.file("blob.xyz", &[0xff, 0xfe, 0x00, 0x01, 0x02]);
    assert_eq!(
        error_of(&fixture.one_shot(&["info", &unknown])),
        "No preview is available for this file format."
    );
    assert_eq!(
        error_of(&fixture.one_shot(&["info", "relative.txt"])),
        "This file is no longer available."
    );
    assert_eq!(
        error_of(&fixture.one_shot(&["info", "/nonexistent/x.txt"])),
        "This file is no longer available."
    );
    assert_eq!(
        error_of(&fixture.one_shot(&["explode", &binary])),
        "Unknown preview request."
    );
    assert_eq!(
        error_of(&fixture.one_shot(&["page", &binary])),
        "Unknown preview request."
    );
}

#[test]
fn the_preferences_can_switch_previews_off_or_lower_the_size_limit() {
    let fixture = Fixture::new();
    let path = fixture.file("big.txt", &vec![b'x'; 2_000_000]);
    let off = fixture.preferences(&json!({"enabled": false}));
    let output = fixture
        .command()
        .env("BINGUX_CONFIG_BIN", &off)
        .args(["info", &path])
        .output()
        .expect("runs");
    assert_eq!(
        error_of(&serde_json::from_slice(&output.stdout).expect("JSON")),
        "File previews are disabled."
    );
    let small = fixture.preferences(&json!({"maxMegabytes": 1}));
    let output = fixture
        .command()
        .env("BINGUX_CONFIG_BIN", &small)
        .args(["info", &path])
        .output()
        .expect("runs");
    assert_eq!(
        error_of(&serde_json::from_slice(&output.stdout).expect("JSON")),
        "This file is too large to preview (1 MB limit)."
    );
    // Without preferences the file is below the hard cap and a preview is made, cut to 256 KiB.
    let info = fixture.one_shot(&["info", &path]);
    assert_eq!(info["truncated"], true);
}

#[test]
fn a_table_file_and_a_database_read_as_tables() {
    let fixture = Fixture::new();
    let csv = fixture.file("t.csv", b"a,b\n1,2\n");
    let info = fixture.one_shot(&["info", &csv]);
    assert_eq!(info["format"], "table");
    assert!(
        info["renderedText"]
            .as_str()
            .unwrap_or_default()
            .contains("<th>a</th><th>b</th></tr><tr><td>1</td><td>2</td>")
    );

    let database = fixture.root.path().join("x.sqlite");
    rusqlite::Connection::open(&database)
        .expect("a database")
        .execute_batch(
            "CREATE TABLE notes (id INTEGER, text TEXT); INSERT INTO notes VALUES (1, 'first');",
        )
        .expect("a table");
    let path = database.to_string_lossy().into_owned();
    let info = fixture.one_shot(&["info", &path]);
    assert_eq!(info["kind"], "database");
    assert_eq!(info["tables"], json!(["notes"]));
    assert_eq!(info["rows"], json!([["1", "first"]]));
    let table = fixture.one_shot(&["table", &path, "notes", "0"]);
    assert_eq!(table["columns"], json!(["id", "text"]));
    assert_eq!(table["hasMore"], false);
}

#[test]
fn a_pdf_has_pages_that_render_to_png() {
    let fixture = Fixture::new();
    let path = fixture.file("a.pdf", PDF.as_bytes());
    let info = fixture.one_shot(&["info", &path]);
    assert_eq!(info["kind"], "pdf");
    assert_eq!(info["pages"], json!([{"width": 200.0, "height": 100.0}]));
    let page = fixture.one_shot(&["page", &path, "0", "100"]);
    let image = page["image"].as_str().expect("an image");
    let png = base64::engine::general_purpose::STANDARD
        .decode(
            image
                .strip_prefix("data:image/png;base64,")
                .expect("a PNG data URL"),
        )
        .expect("base64");
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    assert_eq!(
        error_of(&fixture.one_shot(&["page", &path, "3", "100"])),
        "This page is not available."
    );
    let warm = fixture.one_shot(&["warm", &path, "256"]);
    assert_eq!(warm["info"]["kind"], "pdf");
    assert_eq!(warm["pages"].as_array().map(Vec::len), Some(1));
}

#[test]
fn a_picture_reports_its_size_and_colour_space_and_renders() {
    let fixture = Fixture::new();
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(PNG)
        .expect("base64");
    let path = fixture.file("p.png", &bytes);
    let info = fixture.one_shot(&["info", &path]);
    assert_eq!(info["kind"], "image");
    assert_eq!(info["pages"], json!([{"width": 1, "height": 1}]));
    assert_eq!(info["image"]["colourSpace"], "RGB with alpha");
    let page = fixture.one_shot(&["page", &path, "0", "64"]);
    assert!(
        page["image"]
            .as_str()
            .is_some_and(|image| image.starts_with("data:image/png;base64,"))
    );
    assert_eq!(
        error_of(&fixture.one_shot(&["page", &fixture.file("a.txt", b"x"), "0", "64"])),
        "This document has no image pages."
    );
}

#[test]
fn a_zip_is_listed_and_not_unpacked() {
    let fixture = Fixture::new();
    let path = fixture.root.path().join("a.zip");
    let mut writer = zip_writer(&path);
    writer
        .0
        .start_file("hello.txt", zip::write::SimpleFileOptions::default())
        .expect("entry");
    writer.0.write_all(b"hello").expect("data");
    writer.0.finish().expect("zip");
    let info = fixture.one_shot(&["info", &path.to_string_lossy()]);
    assert_eq!(info["format"], "archive");
    assert_eq!(info["frontmatter"]["Contents"], "1 entries");
}

struct Zip(zip::ZipWriter<fs::File>);

fn zip_writer(path: &Path) -> Zip {
    Zip(zip::ZipWriter::new(fs::File::create(path).expect("a file")))
}

/// The worker with its pipes; a line it prints is read on a thread, so a test never waits for ever.
struct Worker {
    child: Child,
    input: ChildStdin,
    lines: Receiver<Value>,
}

impl Worker {
    fn start(fixture: &Fixture) -> Self {
        let mut child = fixture
            .command()
            .arg("serve")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("the worker starts");
        let input = child.stdin.take().expect("a stdin");
        let output = child.stdout.take().expect("a stdout");
        let (sender, lines) = mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(output).lines().map_while(Result::ok) {
                if let Ok(value) = serde_json::from_str(&line) {
                    let _ = sender.send(value);
                }
            }
        });
        let worker = Self {
            child,
            input,
            lines,
        };
        assert_eq!(worker.next(), json!({"ready": true}));
        worker
    }

    fn send(&mut self, line: &Value) {
        writeln!(self.input, "{line}").expect("a line goes in");
    }

    fn next(&self) -> Value {
        self.lines
            .recv_timeout(Duration::from_secs(40))
            .expect("the worker answers")
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn the_worker_answers_requests_by_id_and_keeps_errors_apart() {
    let fixture = Fixture::new();
    let text = fixture.file("a.txt", b"worker text");
    let pdf = fixture.file("a.pdf", PDF.as_bytes());
    let mut worker = Worker::start(&fixture);
    worker.send(&json!({"op": "request", "id": 7, "args": ["info", text]}));
    let answer = worker.next();
    assert_eq!(answer["id"], 7);
    assert_eq!(answer["data"]["text"], "worker text");
    // A second ask for the same file is the same answer.
    worker.send(&json!({"op": "request", "id": 8, "args": ["info", text]}));
    let again = worker.next();
    assert_eq!(
        (again["id"].clone(), again["data"]["text"].clone()),
        (json!(8), json!("worker text"))
    );
    worker.send(&json!({"op": "request", "id": 9, "args": ["info", "/nonexistent/a.txt"]}));
    assert_eq!(
        worker.next(),
        json!({"id": 9, "data": {"error": "This file is no longer available."}})
    );
    worker.send(&json!({"op": "request", "id": 10, "args": ["fly", text]}));
    assert_eq!(
        worker.next(),
        json!({"id": 10, "data": {"error": "Unknown preview request."}})
    );
    worker.send(&json!({"op": "request", "id": 11, "args": ["page", pdf, "0", "300"]}));
    let page = worker.next();
    assert_eq!(page["id"], 11);
    assert!(
        page["data"]["image"]
            .as_str()
            .is_some_and(|image| image.starts_with("data:image/png")),
        "{page}"
    );
    worker.send(&json!({"op": "request", "id": 12, "args": ["page", pdf, 0, 200]}));
    assert_eq!(worker.next()["id"], 12, "a narrower page is served too");
    worker.send(&json!("not an object"));
    worker.send(&json!({"op": "cancel", "id": 99}));
}

#[test]
fn the_worker_prepares_preloaded_files_and_says_so() {
    let fixture = Fixture::new();
    let pdf = fixture.file("a.pdf", PDF.as_bytes());
    let mut worker = Worker::start(&fixture);
    worker.send(&json!({"op": "preload", "paths": [pdf, "relative", 3]}));
    assert_eq!(worker.next(), json!({"preloaded": pdf}));
    // The first page was kept at the width of the preparation, so a narrower ask is answered from it.
    worker.send(&json!({"op": "request", "id": 1, "args": ["page", pdf, "0", "500"]}));
    let page = worker.next();
    assert_eq!(page["id"], 1);
    assert!(page["data"]["image"].is_string());
    worker.send(&json!({"op": "request", "id": 2, "args": ["info", pdf]}));
    assert_eq!(worker.next()["data"]["kind"], "pdf");
}
