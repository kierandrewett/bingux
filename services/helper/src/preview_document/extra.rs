//! Small, bounded previews of archives, tables, mail and the frontmatter of notes. Archives are listed, never extracted.

use std::io::{Read, Seek};
use std::path::Path;

use serde_json::{Map, Value, json};

use super::document::suffix;
use super::text::{escape, head, thousands};
use super::{Failure, Outcome, reader_html};

pub const SUFFIXES: [&str; 10] = [
    ".zip", ".tar", ".tgz", ".gz", ".bz2", ".xz", ".csv", ".tsv", ".eml", ".epub",
];
const LIMIT: usize = 256 * 1024;
const FRONTMATTER_LIMIT: usize = 16384;
const ARCHIVE_ROWS: usize = 200;

/// The lines of `text` with their endings, split where Python's `str.splitlines` splits.
fn lines_with_endings(text: &str) -> Vec<&str> {
    let mut lines = Vec::new();
    let mut start = 0;
    let mut chars = text.char_indices().peekable();
    while let Some((index, c)) = chars.next() {
        let end = match c {
            '\r' => {
                if let Some(&(next, '\n')) = chars.peek() {
                    chars.next();
                    next + 1
                } else {
                    index + 1
                }
            }
            '\n' | '\u{b}' | '\u{c}' | '\u{1c}'..='\u{1e}' | '\u{85}' | '\u{2028}' | '\u{2029}' => {
                index + c.len_utf8()
            }
            _ => continue,
        };
        lines.push(&text[start..end]);
        start = end;
    }
    if start < text.len() {
        lines.push(&text[start..]);
    }
    lines
}

/// A scalar or a structure as the preview shows a frontmatter value: scalars as text, lists of scalars joined by commas, the rest as JSON.
fn fact_text(value: &Value) -> String {
    match value {
        Value::Array(items)
            if items
                .iter()
                .all(|item| !item.is_array() && !item.is_object()) =>
        {
            items.iter().map(scalar_text).collect::<Vec<_>>().join(", ")
        }
        Value::Array(_) | Value::Object(_) => json_text(value),
        scalar => scalar_text(scalar),
    }
}

fn scalar_text(value: &Value) -> String {
    match value {
        Value::Null => "None".to_owned(),
        Value::Bool(true) => "True".to_owned(),
        Value::Bool(false) => "False".to_owned(),
        Value::String(text) => text.clone(),
        Value::Number(number) => number.as_i64().map_or_else(
            || {
                number.as_u64().map_or_else(
                    || super::text::float_text(number.as_f64().unwrap_or(0.0)),
                    |n| n.to_string(),
                )
            },
            |n| n.to_string(),
        ),
        other => json_text(other),
    }
}

/// JSON with `, ` and `: ` between items and non-ASCII text left as it is.
fn json_text(value: &Value) -> String {
    match value {
        Value::Array(items) => format!(
            "[{}]",
            items.iter().map(json_text).collect::<Vec<_>>().join(", ")
        ),
        Value::Object(entries) => format!(
            "{{{}}}",
            entries
                .iter()
                .map(|(key, value)| format!("{}: {}", Value::String(key.clone()), json_text(value)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Value::Number(number) if number.is_f64() => {
            super::text::float_text(number.as_f64().unwrap_or(0.0))
        }
        scalar => scalar.to_string(),
    }
}

fn yaml_value(yaml: &yaml_rust2::Yaml) -> Value {
    use yaml_rust2::Yaml;
    match yaml {
        Yaml::Real(text) => text
            .parse::<f64>()
            .ok()
            .and_then(serde_json::Number::from_f64)
            .map_or_else(|| json!(text), Value::Number),
        Yaml::Integer(number) => json!(number),
        Yaml::String(text) => json!(text),
        Yaml::Boolean(flag) => json!(flag),
        Yaml::Array(items) => Value::Array(items.iter().map(yaml_value).collect()),
        Yaml::Hash(entries) => Value::Object(
            entries
                .iter()
                .map(|(key, value)| (scalar_text(&yaml_value(key)), yaml_value(value)))
                .collect(),
        ),
        Yaml::Null | Yaml::BadValue | Yaml::Alias(_) => Value::Null,
    }
}

struct Events {
    count: usize,
    alias: bool,
}

impl yaml_rust2::parser::MarkedEventReceiver for Events {
    fn on_event(&mut self, event: yaml_rust2::parser::Event, _: yaml_rust2::scanner::Marker) {
        self.count += 1;
        self.alias |= matches!(event, yaml_rust2::parser::Event::Alias(_));
    }
}

/// A YAML mapping, without aliases and within a bounded size, or `None` when it is not one.
fn parse_yaml(source: &str) -> Option<Value> {
    let mut events = Events {
        count: 0,
        alias: false,
    };
    yaml_rust2::parser::Parser::new_from_str(source)
        .load(&mut events, false)
        .ok()?;
    // Do not expand aliases or construct application objects.
    if events.alias || events.count > 1024 {
        return None;
    }
    let documents = yaml_rust2::YamlLoader::load_from_str(source).ok()?;
    match documents.first() {
        None | Some(yaml_rust2::Yaml::Null) => Some(json!({})),
        Some(yaml @ yaml_rust2::Yaml::Hash(_)) => Some(yaml_value(yaml)),
        Some(_) => None,
    }
}

/// The frontmatter of a note: the text after it, its first 32 entries as facts, and a warning when it could not be read.
pub fn frontmatter(text: &str) -> (String, Value, String) {
    let unchanged = || (text.to_owned(), json!({}), String::new());
    let lines = lines_with_endings(text);
    let Some(first) = lines.first() else {
        return unchanged();
    };
    let marker = first.trim_matches(|c| matches!(c, '\u{feff}' | '\r' | '\n'));
    if marker != "---" && marker != "+++" {
        return unchanged();
    }
    let Some(end) = (1..lines.len().min(256)).find(|&index| lines[index].trim() == marker) else {
        return unchanged();
    };
    let source: String = lines[1..end].concat();
    if source.len() > FRONTMATTER_LIMIT {
        return (
            text.to_owned(),
            json!({}),
            "Frontmatter is too large to display.".to_owned(),
        );
    }
    let parsed = if marker == "+++" {
        toml::from_str::<Value>(&source).ok()
    } else {
        parse_yaml(&source)
    };
    let Some(Value::Object(data)) = parsed else {
        return (
            text.to_owned(),
            json!({}),
            "Frontmatter could not be parsed.".to_owned(),
        );
    };
    let facts: Map<String, Value> = data
        .iter()
        .take(32)
        .map(|(key, value)| (head(key, 80), Value::String(head(&fact_text(value), 512))))
        .collect();
    (
        lines[end + 1..].concat(),
        Value::Object(facts),
        String::new(),
    )
}

fn table(headers: &[String], rows: &[Vec<String>]) -> String {
    let cell =
        |value: &str, tag: &str| format!("<{tag}>{}</{tag}>", escape(&head(value, 512), true));
    let mut out = String::from("<table cellspacing=\"8\"><tr>");
    out.extend(headers.iter().map(|header| cell(header, "th")));
    out.push_str("</tr>");
    for row in rows {
        out.push_str("<tr>");
        out.extend(row.iter().map(|value| cell(value, "td")));
        out.push_str("</tr>");
    }
    out.push_str("</table>");
    out
}

fn read_limited(path: &Path) -> Outcome<(Vec<u8>, bool)> {
    let mut data = Vec::new();
    std::fs::File::open(path)?
        .take(LIMIT as u64 + 1)
        .read_to_end(&mut data)?;
    let truncated = data.len() > LIMIT;
    data.truncate(LIMIT);
    Ok((data, truncated))
}

fn delimited(path: &Path, delimiter: u8) -> Outcome<Value> {
    let (data, truncated) = read_limited(path)?;
    let text =
        String::from_utf8_lossy(data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&data)).into_owned();
    let mut reader = csv::ReaderBuilder::new()
        .has_headers(false)
        .flexible(true)
        .delimiter(delimiter)
        .from_reader(text.as_bytes());
    let mut rows: Vec<Vec<String>> = Vec::new();
    for record in reader.records() {
        let Ok(record) = record else { break };
        rows.push(record.iter().take(30).map(str::to_owned).collect());
        if rows.len() >= 101 {
            break;
        }
    }
    let headers = rows.first().cloned().unwrap_or_default();
    Ok(json!({
        "kind": "text",
        "format": "table",
        "text": "",
        "renderedText": table(&headers, rows.get(1..).unwrap_or_default()),
        "truncated": truncated || rows.len() >= 101,
    }))
}

fn body_part<'a>(
    mail: &'a mailparse::ParsedMail<'a>,
    subtype: &str,
) -> Option<&'a mailparse::ParsedMail<'a>> {
    let wanted = format!("text/{subtype}");
    if mail.ctype.mimetype == wanted
        && mail.get_content_disposition().disposition != mailparse::DispositionType::Attachment
    {
        return Some(mail);
    }
    mail.subparts
        .iter()
        .find_map(|part| body_part(part, subtype))
}

fn mail(path: &Path) -> Outcome<Value> {
    let (data, truncated) = read_limited(path)?;
    let parsed = mailparse::parse_mail(&data).map_err(|error| Failure::new(error.to_string()))?;
    let mut facts = Map::new();
    for key in ["Subject", "From", "To", "Date"] {
        if let Some(value) = parsed
            .headers
            .iter()
            .find(|header| header.get_key_ref().eq_ignore_ascii_case(key))
        {
            let value = value.get_value();
            if !value.is_empty() {
                facts.insert(key.to_owned(), Value::String(head(&value, 512)));
            }
        }
    }
    let body = body_part(&parsed, "plain")
        .map(|part| (part, false))
        .or_else(|| body_part(&parsed, "html").map(|part| (part, true)));
    let content = body
        .and_then(|(part, _)| part.get_body().ok())
        .unwrap_or_default();
    let rendered = match body {
        Some((_, true)) => reader_html::sanitise(&content, path),
        _ => format!("<pre>{}</pre>", escape(&content, true)),
    };
    Ok(json!({
        "kind": "text",
        "format": "email",
        "text": content,
        "renderedText": rendered,
        "frontmatter": facts,
        "truncated": truncated,
    }))
}

fn zip_rows(file: std::fs::File) -> Outcome<(Vec<Vec<String>>, usize)> {
    let mut archive =
        zip::ZipArchive::new(file).map_err(|error| Failure::new(error.to_string()))?;
    let count = archive.len();
    let mut rows = Vec::new();
    for index in 0..count.min(ARCHIVE_ROWS) {
        let item = archive
            .by_index_raw(index)
            .map_err(|error| Failure::new(error.to_string()))?;
        rows.push(vec![
            item.name().to_owned(),
            format!("{} B", thousands(item.size())),
        ]);
    }
    Ok((rows, count))
}

/// The reader of a tar file that may be compressed, told by its first bytes.
fn tar_reader<R: Read + Seek + 'static>(mut file: R) -> std::io::Result<Box<dyn Read>> {
    let mut magic = [0u8; 6];
    let read = file.read(&mut magic)?;
    file.rewind()?;
    let magic = &magic[..read];
    Ok(if magic.starts_with(&[0x1f, 0x8b]) {
        Box::new(flate2::read::MultiGzDecoder::new(file))
    } else if magic.starts_with(b"BZh") {
        Box::new(bzip2::read::BzDecoder::new(file))
    } else if magic.starts_with(&[0xfd, b'7', b'z', b'X', b'Z', 0]) {
        Box::new(xz2::read::XzDecoder::new(file))
    } else {
        Box::new(file)
    })
}

fn tar_rows(file: std::fs::File) -> Outcome<Vec<Vec<String>>> {
    // Streaming iteration avoids decompressing the entire archive into memory.
    let mut archive = tar::Archive::new(tar_reader(file)?);
    let mut rows = Vec::new();
    for entry in archive.entries()? {
        let entry = entry?;
        let name = entry
            .path()
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_default();
        rows.push(vec![
            name,
            format!("{} B", thousands(entry.header().size().unwrap_or(0))),
        ]);
        if rows.len() >= ARCHIVE_ROWS {
            break;
        }
    }
    Ok(rows)
}

fn archive(path: &Path, zip: bool) -> Outcome<Value> {
    let file = std::fs::File::open(path)?;
    let (rows, count) = if zip {
        zip_rows(file)?
    } else {
        let rows = tar_rows(file)?;
        let count = rows.len();
        (rows, count)
    };
    let more = count >= ARCHIVE_ROWS;
    Ok(json!({
        "kind": "text",
        "format": "archive",
        "text": "",
        "renderedText": table(&["Name".to_owned(), "Size".to_owned()], &rows),
        "truncated": more,
        "frontmatter": {"Contents": format!("{count}{} entries", if more { "+" } else { "" })},
    }))
}

/// The preview of a file with one of the [`SUFFIXES`].
pub fn preview(path: &Path) -> Outcome<Value> {
    match suffix(path).as_str() {
        ".csv" => delimited(path, b','),
        ".tsv" => delimited(path, b'\t'),
        ".eml" => mail(path),
        ".zip" | ".epub" => archive(path, true),
        _ => archive(path, false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn yaml_frontmatter_becomes_facts_and_the_note_loses_it() {
        let (body, facts, warning) = frontmatter(
            "---\ntitle: Hello\ntags: [a, b]\ndraft: true\nnested: {k: 1}\nnothing:\n---\n# Body\n",
        );
        assert_eq!(body, "# Body\n");
        assert_eq!(warning, "");
        assert_eq!(facts["title"], "Hello");
        assert_eq!(facts["tags"], "a, b");
        assert_eq!(facts["draft"], "True");
        assert_eq!(facts["nested"], "{\"k\": 1}");
        assert_eq!(facts["nothing"], "None");
    }

    #[test]
    fn toml_frontmatter_is_read_between_plus_signs() {
        let (body, facts, _) = frontmatter("+++\ntitle = \"T\"\nweight = 3\n+++\ntext");
        assert_eq!(body, "text");
        assert_eq!(facts["title"], "T");
        assert_eq!(facts["weight"], "3");
    }

    #[test]
    fn a_note_without_a_closing_marker_or_with_a_broken_one_is_left_alone() {
        let plain = "# Just a note\n---\nnot front matter\n";
        assert_eq!(
            frontmatter(plain),
            (plain.to_owned(), json!({}), String::new())
        );
        let open = "---\ntitle: x\nno end\n";
        assert_eq!(frontmatter(open).0, open);
        let broken = "---\n: : :\n  - [\n---\nbody";
        let (body, facts, warning) = frontmatter(broken);
        assert_eq!(
            (body.as_str(), warning.as_str()),
            (broken, "Frontmatter could not be parsed.")
        );
        assert_eq!(facts, json!({}));
        let alias = "---\na: &x 1\nb: *x\n---\nbody";
        assert_eq!(frontmatter(alias).2, "Frontmatter could not be parsed.");
        let list = "---\n- a\n- b\n---\nbody";
        assert_eq!(frontmatter(list).2, "Frontmatter could not be parsed.");
    }

    #[test]
    fn frontmatter_over_sixteen_kilobytes_is_refused() {
        let big = format!("---\nkey: {}\n---\nbody", "x".repeat(17_000));
        assert_eq!(frontmatter(&big).2, "Frontmatter is too large to display.");
    }

    #[test]
    fn a_table_is_escaped_and_cut_to_cells_of_512_characters() {
        let html = table(
            &["a<b".to_owned()],
            &[vec!["x".repeat(600), "\"q\"".to_owned()]],
        );
        assert!(html.starts_with("<table cellspacing=\"8\"><tr><th>a&lt;b</th></tr><tr><td>"));
        assert!(html.contains(&format!("<td>{}</td>", "x".repeat(512))));
        assert!(html.contains("<td>&quot;q&quot;</td></tr></table>"));
    }

    #[test]
    fn a_csv_file_is_a_table_with_its_first_row_as_the_header() {
        let directory = tempfile::tempdir().expect("a directory");
        let path = directory.path().join("t.csv");
        std::fs::write(&path, "name,note\nA,\"x, y\"\nB,2\n").expect("csv");
        let preview = preview(&path).expect("a preview");
        assert_eq!(preview["format"], "table");
        assert_eq!(
            preview["renderedText"],
            "<table cellspacing=\"8\"><tr><th>name</th><th>note</th></tr><tr><td>A</td><td>x, y</td></tr><tr><td>B</td><td>2</td></tr></table>"
        );
        assert_eq!(preview["truncated"], false);
    }

    #[test]
    fn a_zip_and_a_tar_are_listed_with_sizes() {
        let directory = tempfile::tempdir().expect("a directory");
        let zip_path = directory.path().join("a.zip");
        let mut writer = zip::ZipWriter::new(std::fs::File::create(&zip_path).expect("file"));
        writer
            .start_file("dir/one.txt", zip::write::SimpleFileOptions::default())
            .expect("entry");
        writer.write_all(&[b'x'; 1500]).expect("data");
        writer.finish().expect("zip");
        let listed = preview(&zip_path).expect("zip listing");
        assert_eq!(listed["frontmatter"]["Contents"], "1 entries");
        assert!(
            listed["renderedText"]
                .as_str()
                .unwrap_or_default()
                .contains("<td>dir/one.txt</td><td>1,500 B</td>")
        );

        let tar_path = directory.path().join("a.tar");
        let mut builder = tar::Builder::new(std::fs::File::create(&tar_path).expect("file"));
        let mut header = tar::Header::new_gnu();
        header.set_size(3);
        header.set_cksum();
        builder
            .append_data(&mut header, "n.txt", &b"abc"[..])
            .expect("entry");
        builder.finish().expect("tar");
        let listed = preview(&tar_path).expect("tar listing");
        assert!(
            listed["renderedText"]
                .as_str()
                .unwrap_or_default()
                .contains("<td>n.txt</td><td>3 B</td>")
        );
        assert_eq!(listed["truncated"], false);
    }

    #[test]
    fn mail_shows_its_headers_and_prefers_the_plain_part() {
        let directory = tempfile::tempdir().expect("a directory");
        let path = directory.path().join("m.eml");
        std::fs::write(
            &path,
            "Subject: Hi <there>\r\nFrom: a@example.com\r\nTo: b@example.com\r\nContent-Type: multipart/alternative; boundary=XX\r\n\r\n--XX\r\nContent-Type: text/html\r\n\r\n<b>html</b>\r\n--XX\r\nContent-Type: text/plain\r\n\r\nplain & text\r\n--XX--\r\n",
        )
        .expect("mail");
        let preview = preview(&path).expect("a preview");
        assert_eq!(preview["format"], "email");
        assert_eq!(preview["frontmatter"]["Subject"], "Hi <there>");
        assert!(
            preview["renderedText"]
                .as_str()
                .unwrap_or_default()
                .starts_with("<pre>plain &amp; text")
        );
    }
}
