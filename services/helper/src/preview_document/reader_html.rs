//! Document markup shown without running it: Markdown and HTML become a small set of safe tags.
//!
//! Scripts, styles, frames and embedded objects are dropped; only a handful of layout tags and attributes survive, and an image
//! is kept when it is a `data:image/` URL or a local file below the document's own folder. Nothing remote is fetched.

use std::path::Path;

use pulldown_cmark::{CowStr, Event, Options, Parser, Tag, TagEnd, html};

use super::text::{escape, file_uri, unquote};

const HIDDEN: [&str; 5] = ["script", "style", "head", "iframe", "object"];
const ALLOWED: [&str; 33] = [
    "p",
    "br",
    "hr",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "b",
    "strong",
    "i",
    "em",
    "u",
    "s",
    "pre",
    "code",
    "blockquote",
    "ul",
    "ol",
    "li",
    "table",
    "thead",
    "tbody",
    "tr",
    "td",
    "th",
    "div",
    "span",
    "img",
    "a",
    "sup",
    "sub",
];
/// The most bytes of a local image that is allowed into a preview.
const MAX_LOCAL_IMAGE: u64 = 16 * 1024 * 1024;

/// `text` of `kind` (`markdown` or `html`) as safe markup; `path` is the document, whose folder local images come from.
pub fn formatted_text(text: &str, kind: &str, path: &Path) -> String {
    if kind == "markdown" {
        return sanitise(&markdown_html(text), path);
    }
    sanitise(text, path)
}

/// Markdown as HTML in the dialect of the usual document converters: tables, footnotes collected in a list at the end, definition
/// lists, heading attributes, and abbreviation definitions that leave no text behind.
fn markdown_html(text: &str) -> String {
    let text = without_abbreviations(text);
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_DEFINITION_LIST
        | Options::ENABLE_HEADING_ATTRIBUTES;
    let mut rendered = String::new();
    html::push_html(
        &mut rendered,
        footnotes_last(Parser::new_ext(&text, options)).into_iter(),
    );
    rendered
}

/// `text` without its abbreviation definition lines (`*[HTML]: Hyper Text Markup Language`), which are not shown.
fn without_abbreviations(text: &str) -> String {
    let mut fence: Option<&str> = None;
    let mut kept = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim_start();
        let marker = if trimmed.starts_with("```") {
            Some("```")
        } else if trimmed.starts_with("~~~") {
            Some("~~~")
        } else {
            None
        };
        match (fence, marker) {
            (None, Some(marker)) => fence = Some(marker),
            (Some(open), Some(marker)) if open == marker => fence = None,
            _ => {}
        }
        let definition = fence.is_none()
            && line.starts_with("*[")
            && line
                .find("]:")
                .is_some_and(|end| end > 2 && !line[2..end].contains(']'));
        if !definition {
            kept.push_str(line);
        }
    }
    kept
}

/// The events with each footnote's text moved into one list after the document, numbered by first reference, and each reference
/// a superscript number.
fn footnotes_last<'a>(events: impl Iterator<Item = Event<'a>>) -> Vec<Event<'a>> {
    type Note<'a> = (CowStr<'a>, Vec<Event<'a>>);
    let mut body = Vec::new();
    let mut definitions: Vec<Note<'a>> = Vec::new();
    let mut current: Option<Note<'a>> = None;
    let mut referenced: Vec<CowStr<'a>> = Vec::new();
    for event in events {
        match event {
            Event::Start(Tag::FootnoteDefinition(label)) => current = Some((label, Vec::new())),
            Event::End(TagEnd::FootnoteDefinition) => definitions.extend(current.take()),
            other => {
                let other = if let Event::FootnoteReference(label) = other {
                    let number = referenced
                        .iter()
                        .position(|seen| *seen == label)
                        .unwrap_or_else(|| {
                            referenced.push(label);
                            referenced.len() - 1
                        })
                        + 1;
                    Event::Html(
                        format!(
                            "<sup id=\"fnref:{number}\"><a href=\"#fn:{number}\">{number}</a></sup>"
                        )
                        .into(),
                    )
                } else {
                    other
                };
                match &mut current {
                    Some((_, inside)) => inside.push(other),
                    None => body.push(other),
                }
            }
        }
    }
    let mut list = Vec::new();
    for (index, label) in referenced.iter().enumerate() {
        let Some(position) = definitions.iter().position(|(name, _)| name == label) else {
            continue;
        };
        let (_, mut inside) = definitions.swap_remove(position);
        let number = index + 1;
        let back = format!(" <a href=\"#fnref:{number}\">\u{21a9}</a>");
        match inside
            .iter()
            .rposition(|event| matches!(event, Event::End(TagEnd::Paragraph)))
        {
            Some(last) if last + 1 == inside.len() => inside.insert(last, Event::Html(back.into())),
            _ => inside.push(Event::Html(format!("<p>{back}</p>").into())),
        }
        list.push(Event::Html(format!("<li id=\"fn:{number}\">\n").into()));
        list.extend(inside);
        list.push(Event::Html("</li>\n".into()));
    }
    if !list.is_empty() {
        body.push(Event::Html(
            "<div class=\"footnote\">\n<hr />\n<ol>\n".into(),
        ));
        body.extend(list);
        body.push(Event::Html("</ol>\n</div>\n".into()));
    }
    body
}

struct Attribute {
    name: String,
    value: Option<String>,
}

enum Markup {
    Start {
        tag: String,
        attributes: Vec<Attribute>,
        empty: bool,
    },
    End(String),
    Ignored,
}

fn is_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r' | 0x0c)
}

/// The markup that starts at `at` (a `<`) and the index after it; `None` when the text ends inside it, and `Some(None)` when the
/// `<` is plain text.
fn markup(text: &str, at: usize) -> Option<Option<(Markup, usize)>> {
    let bytes = text.as_bytes();
    let next = *bytes.get(at + 1)?;
    if text[at..].starts_with("<!--") {
        let end = text[at + 4..].find("-->")?;
        return Some(Some((Markup::Ignored, at + 4 + end + 3)));
    }
    if next == b'!' || next == b'?' {
        let end = text[at..].find('>')?;
        return Some(Some((Markup::Ignored, at + end + 1)));
    }
    if next == b'/' {
        let name_start = at + 2;
        if !bytes.get(name_start).is_some_and(u8::is_ascii_alphabetic) {
            if bytes.get(name_start) == Some(&b'>') {
                return Some(Some((Markup::Ignored, name_start + 1)));
            }
            let Some(end) = text[at..].find('>') else {
                return Some(None);
            };
            return Some(Some((Markup::Ignored, at + end + 1)));
        }
        let end = text[at..].find('>')?;
        let name: String = text[name_start..at + end]
            .chars()
            .take_while(|c| !c.is_ascii_whitespace() && *c != '/')
            .collect();
        return Some(Some((Markup::End(name.to_lowercase()), at + end + 1)));
    }
    if !next.is_ascii_alphabetic() {
        return Some(None);
    }
    let name_end = (at + 1..bytes.len())
        .find(|&index| is_space(bytes[index]) || bytes[index] == b'/' || bytes[index] == b'>');
    let name_end = name_end?;
    let tag = text[at + 1..name_end].to_lowercase();
    let mut index = name_end;
    let mut attributes = Vec::new();
    let mut empty = false;
    loop {
        while index < bytes.len() && (is_space(bytes[index]) || bytes[index] == b'/') {
            if bytes[index] == b'/' && bytes.get(index + 1) == Some(&b'>') {
                empty = true;
            }
            index += 1;
        }
        if bytes.get(index)? == &b'>' {
            return Some(Some((
                Markup::Start {
                    tag,
                    attributes,
                    empty,
                },
                index + 1,
            )));
        }
        let start = index;
        while index < bytes.len()
            && !is_space(bytes[index])
            && !matches!(bytes[index], b'/' | b'>' | b'=')
        {
            index += 1;
        }
        if index == start {
            index += 1;
            continue;
        }
        let name = text[start..index].to_lowercase();
        while index < bytes.len() && is_space(bytes[index]) {
            index += 1;
        }
        let mut value = None;
        if bytes.get(index) == Some(&b'=') {
            index += 1;
            while index < bytes.len() && is_space(bytes[index]) {
                index += 1;
            }
            match bytes.get(index)? {
                quote @ (b'"' | b'\'') => {
                    let close = text[index + 1..].find(char::from(*quote))?;
                    value = Some(text[index + 1..index + 1 + close].to_owned());
                    index += close + 2;
                }
                _ => {
                    let start = index;
                    while index < bytes.len() && !is_space(bytes[index]) && bytes[index] != b'>' {
                        index += 1;
                    }
                    value = Some(text[start..index].to_owned());
                }
            }
        }
        attributes.push(Attribute {
            name,
            value: value.map(|value| html_escape::decode_html_entities(&value).into_owned()),
        });
    }
}

/// `(scheme, has a host, path)` of a URL reference.
fn split_url(url: &str) -> (&str, bool, &str) {
    let mut scheme = "";
    let mut rest = url;
    if let Some(colon) = url.find(':')
        && colon > 0
        && url.as_bytes()[0].is_ascii_alphabetic()
        && url[..colon]
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"+-.".contains(&b))
    {
        scheme = &url[..colon];
        rest = &url[colon + 1..];
    }
    let host = rest.starts_with("//");
    let after = if host {
        rest[2..].find('/').map_or("", |slash| &rest[2 + slash..])
    } else {
        rest
    };
    let end = after.find(['?', '#']).unwrap_or(after.len());
    (scheme, host, &after[..end])
}

fn local_image(value: &str, folder: &Path) -> Option<String> {
    let local = folder.join(unquote(split_url(value).2));
    let resolved = std::fs::canonicalize(&local).ok()?;
    let root = std::fs::canonicalize(folder).ok()?;
    let stat = std::fs::metadata(&resolved).ok()?;
    (resolved.starts_with(root) && stat.is_file() && stat.len() < MAX_LOCAL_IMAGE)
        .then(|| file_uri(&resolved))
}

struct Reader<'a> {
    output: String,
    hidden: usize,
    folder: &'a Path,
}

impl Reader<'_> {
    fn start(&mut self, tag: &str, attributes: &[Attribute]) {
        if HIDDEN.contains(&tag) {
            self.hidden += 1;
        }
        if self.hidden > 0 || !ALLOWED.contains(&tag) {
            return;
        }
        let mut kept: Vec<(&str, String)> = Vec::new();
        for Attribute { name, value } in attributes {
            let Some(value) = value.as_deref().filter(|value| !value.is_empty()) else {
                continue;
            };
            match name.as_str() {
                "colspan" | "rowspan" if value.bytes().all(|b| b.is_ascii_digit()) => {
                    kept.push((name, value.to_owned()))
                }
                "src" if tag == "img" => {
                    let (scheme, host, _) = split_url(value);
                    if scheme.is_empty() && !host {
                        if let Some(uri) = local_image(value, self.folder) {
                            kept.push(("src", uri));
                        }
                    } else if value.starts_with("data:image/") {
                        kept.push(("src", value.to_owned()));
                    }
                }
                "alt" => kept.push(("alt", value.to_owned())),
                _ => {}
            }
        }
        if tag == "img" && !kept.iter().any(|(name, _)| *name == "src") {
            return;
        }
        self.output.push('<');
        self.output.push_str(tag);
        for (name, value) in kept {
            self.output
                .push_str(&format!(" {name}=\"{}\"", escape(&value, true)));
        }
        self.output.push('>');
    }

    fn end(&mut self, tag: &str) {
        if HIDDEN.contains(&tag) {
            self.hidden = self.hidden.saturating_sub(1);
        } else if self.hidden == 0 {
            self.output.push_str(&format!("</{tag}>"));
        }
    }

    fn data(&mut self, text: &str) {
        if self.hidden == 0 && !text.is_empty() {
            self.output
                .push_str(&escape(&html_escape::decode_html_entities(text), true));
        }
    }
}

/// `text` with every tag, attribute and image that is not on the short list taken out.
pub fn sanitise(text: &str, path: &Path) -> String {
    let folder = path.parent().unwrap_or(Path::new("/"));
    let mut reader = Reader {
        output: String::new(),
        hidden: 0,
        folder,
    };
    let bytes = text.as_bytes();
    let (mut index, mut data_start) = (0, 0);
    while index < bytes.len() {
        if bytes[index] != b'<' {
            index += 1;
            continue;
        }
        match markup(text, index) {
            // The text ends inside a tag: what is left is dropped.
            None => {
                reader.data(&text[data_start..index]);
                return reader.output;
            }
            Some(None) => index += 1,
            Some(Some((token, after))) => {
                reader.data(&text[data_start..index]);
                index = after;
                data_start = after;
                match token {
                    Markup::Start {
                        tag,
                        attributes,
                        empty,
                    } => {
                        reader.start(&tag, &attributes);
                        if empty {
                            reader.end(&tag);
                        } else if matches!(tag.as_str(), "script" | "style") {
                            let lower = text[index..].to_ascii_lowercase();
                            match lower.find(&format!("</{tag}")) {
                                Some(offset) => {
                                    index += offset;
                                    data_start = index;
                                }
                                None => return reader.output,
                            }
                        }
                    }
                    Markup::End(tag) => reader.end(&tag),
                    Markup::Ignored => {}
                }
            }
        }
    }
    reader.data(&text[data_start..]);
    reader.output
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clean(text: &str) -> String {
        sanitise(text, Path::new("/nonexistent/doc.html"))
    }

    #[test]
    fn scripts_styles_and_heads_vanish_and_layout_stays() {
        assert_eq!(
            clean(
                "<head><title>t</title></head><p class=\"x\" onclick=\"bad()\">a <b>b</b> &amp; c</p><script>if (1 < 2) alert(1)</script><style>p{}</style>"
            ),
            "<p>a <b>b</b> &amp; c</p>"
        );
    }

    #[test]
    fn links_lose_their_target_and_spans_of_cells_stay() {
        assert_eq!(clean("<a href=\"http://x\">go</a>"), "<a>go</a>");
        assert_eq!(
            clean("<td colspan=2 rowspan=\"x\">c</td>"),
            "<td colspan=\"2\">c</td>"
        );
    }

    #[test]
    fn a_remote_image_is_dropped_and_an_embedded_one_kept() {
        assert_eq!(clean("<img src=\"https://x/y.png\" alt=\"a\">"), "");
        assert_eq!(
            clean("<img src=\"data:image/png;base64,AAAA\" alt=\"pic\">"),
            "<img src=\"data:image/png;base64,AAAA\" alt=\"pic\">"
        );
    }

    #[test]
    fn a_local_image_is_kept_below_the_documents_folder_only() {
        let directory = tempfile::tempdir().expect("a directory");
        std::fs::write(directory.path().join("a b.png"), b"x").expect("image");
        let document = directory.path().join("doc.html");
        let kept = sanitise("<img src=\"a%20b.png\">", &document);
        assert!(
            kept.starts_with("<img src=\"file://") && kept.contains("a%20b.png"),
            "{kept}"
        );
        assert_eq!(sanitise("<img src=\"../a b.png\">", &document), "");
        assert_eq!(sanitise("<img src=\"/etc/passwd\">", &document), "");
    }

    #[test]
    fn an_explicitly_closed_empty_tag_also_gets_an_end_tag() {
        assert_eq!(clean("a<br/>b<br>c"), "a<br></br>b<br>c");
    }

    #[test]
    fn text_is_unescaped_then_escaped_again_and_a_bare_angle_bracket_is_text() {
        assert_eq!(
            clean("1 < 2 &lt; 3 &quot;q&quot;"),
            "1 &lt; 2 &lt; 3 &quot;q&quot;"
        );
    }

    #[test]
    fn markdown_becomes_the_safe_tags() {
        let rendered = formatted_text(
            "# Title\n\n* a\n* b\n\n`code` and <script>x</script>",
            "markdown",
            Path::new("/x/doc.md"),
        );
        assert!(
            rendered.contains("<h1>Title</h1>")
                && rendered.contains("<li>a</li>")
                && rendered.contains("<code>code</code>")
        );
        assert!(!rendered.contains("script"));
    }

    #[test]
    fn footnotes_follow_the_text_as_a_numbered_list_and_abbreviation_lines_are_not_shown() {
        let source = "# Head {#id}\n\nOne[^b] and two[^a].\n\n[^a]: Note A.\n[^b]: Note B.\n\n*[HTML]: Hyper Text\nThe HTML.\n";
        let rendered = formatted_text(source, "markdown", Path::new("/x/doc.md"));
        assert!(rendered.starts_with("<h1>Head</h1>"), "{rendered}");
        assert!(
            rendered.contains("One<sup><a>1</a></sup> and two<sup><a>2</a></sup>."),
            "{rendered}"
        );
        assert!(!rendered.contains("Hyper"), "{rendered}");
        let (first, second) = (
            rendered.find("Note B.").expect("note B"),
            rendered.find("Note A.").expect("note A"),
        );
        assert!(
            first < second && rendered.contains("\u{21a9}"),
            "{rendered}"
        );
    }

    #[test]
    fn a_table_keeps_its_cells() {
        let rendered = formatted_text(
            "| A | B |\n|---|:-:|\n| 1 | **2** |\n",
            "markdown",
            Path::new("/x/doc.md"),
        );
        assert!(
            rendered.contains("<th>A</th>") && rendered.contains("<td><strong>2</strong></td>"),
            "{rendered}"
        );
    }
}
