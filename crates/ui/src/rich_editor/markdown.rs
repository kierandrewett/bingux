//! Markdown in and out of a [`Document`].
//!
//! A note is stored as Markdown and edited as a document of styled blocks. Reading goes through the CommonMark parser of
//! `bingux-text` (tables, strikethrough and task lists included); writing is done here so that what a person typed comes back
//! as they would write it: `-` for bullets, `1.` for numbers, fences for code, escapes only where the text would otherwise
//! be markup.

use bingux_text::markdown::{self, Block as Parsed, Inline, ListItem};

use super::model::{Block, Document, Kind, Run, Style};

/// The zero-width space that an older editor kept in an empty block so the block would survive a round trip.
const ANCHOR: char = '\u{200b}';

/// Reads `source` into a document. A note that an older editor stored with a `# \# ` doubled heading marker is repaired.
pub fn from_markdown(source: &str) -> Document {
    let source = source.replace(ANCHOR, "");
    let source = repair_headings(&source);
    let mut blocks = Vec::new();
    let mut tables = 0u32;
    for located in markdown::parse(&source) {
        convert(&located.block, 0, &mut tables, &mut blocks, None);
    }
    Document::new(blocks)
}

/// `# \# ` (a heading whose text starts with the escaped marker of the same level) is the heading alone.
fn repair_headings(source: &str) -> String {
    source
        .lines()
        .map(|line| {
            let level = line
                .chars()
                .take_while(|character| *character == '#')
                .count();
            if (1..=6).contains(&level) {
                let rest = line[level..].trim_start_matches([' ', '\t']);
                let literal = "\\#".repeat(level);
                if line[level..].starts_with([' ', '\t'])
                    && let Some(after) = rest.strip_prefix(literal.as_str())
                    && after.starts_with([' ', '\t'])
                {
                    return format!(
                        "{} {}",
                        "#".repeat(level),
                        after.trim_start_matches([' ', '\t'])
                    );
                }
            }
            line.to_owned()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn runs_of(inlines: &[Inline]) -> Vec<Run> {
    inlines
        .iter()
        .map(|inline| Run {
            text: inline.text.clone(),
            style: Style {
                bold: inline.style.strong,
                italic: inline.style.emphasis,
                strike: inline.style.strike,
                code: inline.style.code,
                link: inline.style.link.clone(),
                image: false,
            },
        })
        .collect()
}

fn block_of(kind: Kind, inlines: &[Inline]) -> Block {
    let mut block = Block::new(kind);
    block.insert_runs(0, runs_of(inlines));
    block
}

/// `quote`: the blocks are inside a quotation.
fn convert(parsed: &Parsed, depth: u8, tables: &mut u32, out: &mut Vec<Block>, quote: Option<()>) {
    match parsed {
        Parsed::Heading { level, text } => out.push(block_of(Kind::Heading(*level), text)),
        Parsed::Paragraph(inlines) => out.push(block_of(
            if quote.is_some() {
                Kind::Quote
            } else {
                Kind::Paragraph
            },
            inlines,
        )),
        Parsed::Code { text, .. } => {
            out.push(Block::plain(Kind::Code, text.trim_end_matches('\n')));
        }
        Parsed::Quote(children) => {
            for child in children {
                convert(child, depth, tables, out, Some(()));
            }
        }
        Parsed::List { start, items } => {
            for item in items {
                convert_item(item, start.is_some(), depth, tables, out);
            }
        }
        Parsed::Rule => out.push(Block::new(Kind::Rule)),
        Parsed::Table { header, rows, .. } => {
            *tables += 1;
            let table = *tables;
            let columns = header.len().max(1);
            let mut push_row = |cells: &[Vec<Inline>]| {
                for column in 0..columns {
                    let inlines = cells.get(column).map_or(&[][..], Vec::as_slice);
                    out.push(block_of(
                        Kind::Cell {
                            table,
                            column: column as u8,
                        },
                        inlines,
                    ));
                }
            };
            push_row(header);
            for row in rows {
                push_row(row);
            }
        }
        Parsed::Html(text) => out.push(Block::plain(Kind::Paragraph, text.trim_end())),
    }
}

fn convert_item(item: &ListItem, ordered: bool, depth: u8, tables: &mut u32, out: &mut Vec<Block>) {
    let kind = match item.task {
        Some(done) => Kind::Task { depth, done },
        None if ordered => Kind::Numbered(depth),
        None => Kind::Bullet(depth),
    };
    let mut first = true;
    for child in &item.blocks {
        match child {
            Parsed::Paragraph(inlines) if first => out.push(block_of(kind, inlines)),
            Parsed::List { start, items } => {
                if first {
                    out.push(Block::new(kind));
                }
                for nested in items {
                    convert_item(
                        nested,
                        start.is_some(),
                        depth.saturating_add(1).min(6),
                        tables,
                        out,
                    );
                }
            }
            other => {
                if first {
                    out.push(Block::new(kind));
                }
                convert(other, depth, tables, out, None);
            }
        }
        first = false;
    }
    if item.blocks.is_empty() {
        out.push(Block::new(kind));
    }
}

// ----- writing

/// Characters that are markup wherever they stand in a line of text.
const SPECIAL: &[char] = &['\\', '`', '*', '_', '[', ']', '<', '>', '~', '|'];

fn escape(text: &str, block_start: bool) -> String {
    let mut out = String::with_capacity(text.len());
    for (index, character) in text.chars().enumerate() {
        let at_start = block_start && index == 0;
        if SPECIAL.contains(&character) {
            out.push('\\');
        } else if at_start && matches!(character, '#' | '-' | '+') {
            out.push('\\');
        }
        out.push(character);
    }
    // A number and a full stop at the start is a list.
    if block_start {
        let digits = out.chars().take_while(char::is_ascii_digit).count();
        if digits > 0 && out[digits..].starts_with('.') {
            out.insert(digits, '\\');
        }
    }
    out
}

fn write_run(run: &Run, first_run: bool) -> String {
    let text = &run.text;
    if text.is_empty() {
        return String::new();
    }
    let style = &run.style;
    if style.image
        && let Some(address) = &style.link
    {
        return format!("![{}]({address})", text.replace(']', "\\]"));
    }
    // Blanks stay outside the delimiters, where Markdown needs them.
    let lead = text.len() - text.trim_start().len();
    let trail = text.trim_end().len();
    let (before, inner, after) = if trail <= lead {
        (text.as_str(), "", "")
    } else {
        (&text[..lead], &text[lead..trail], &text[trail..])
    };
    let mut body = if style.code {
        let fence = if inner.contains('`') { "``" } else { "`" };
        format!("{fence}{inner}{fence}")
    } else {
        escape(inner, first_run && before.is_empty())
    };
    if inner.is_empty() {
        return text.clone();
    }
    if style.italic {
        body = format!("*{body}*");
    }
    if style.bold {
        body = format!("**{body}**");
    }
    if style.strike {
        body = format!("~~{body}~~");
    }
    if let Some(address) = &style.link {
        body = format!("[{body}]({address})");
    }
    format!("{before}{body}{after}")
}

fn write_runs(block: &Block) -> String {
    block
        .runs
        .iter()
        .enumerate()
        .map(|(index, run)| write_run(run, index == 0))
        .collect::<String>()
        // A line break inside a block is a hard break.
        .replace('\n', "  \n")
}

/// The Markdown of `document`.
pub fn to_markdown(document: &Document) -> String {
    let blocks = &document.blocks;
    let mut out = String::new();
    let mut index = 0;
    let mut numbers: Vec<usize> = Vec::new();
    while index < blocks.len() {
        let block = &blocks[index];
        let separate = |out: &mut String| {
            if !out.is_empty() {
                out.push_str("\n\n");
            }
        };
        match block.kind {
            Kind::Paragraph => {
                separate(&mut out);
                out.push_str(&write_runs(block));
            }
            Kind::Heading(level) => {
                separate(&mut out);
                out.push_str(&"#".repeat(usize::from(level)));
                out.push(' ');
                out.push_str(&write_runs(block));
            }
            Kind::Quote => {
                let mut group = Vec::new();
                while index < blocks.len() && blocks[index].kind == Kind::Quote {
                    group.push(write_runs(&blocks[index]));
                    index += 1;
                }
                separate(&mut out);
                let quoted: Vec<String> = group
                    .iter()
                    .map(|text| {
                        text.lines()
                            .map(|line| format!("> {line}"))
                            .collect::<Vec<_>>()
                            .join("\n")
                    })
                    .collect();
                out.push_str(&quoted.join("\n>\n"));
                continue;
            }
            Kind::Bullet(_) | Kind::Numbered(_) | Kind::Task { .. } => {
                separate(&mut out);
                numbers.clear();
                let mut lines = Vec::new();
                let ordered = matches!(block.kind, Kind::Numbered(_));
                while index < blocks.len() && blocks[index].kind.is_list() {
                    let item = &blocks[index];
                    // A list of another kind at the outer level is a list of its own.
                    if item.kind.depth() == 0 && matches!(item.kind, Kind::Numbered(_)) != ordered {
                        break;
                    }
                    let depth = usize::from(item.kind.depth());
                    numbers.truncate(depth + 1);
                    while numbers.len() <= depth {
                        numbers.push(0);
                    }
                    let (marker, width) = match item.kind {
                        Kind::Bullet(_) => ("- ".to_owned(), 2),
                        Kind::Task { done, .. } => {
                            (if done { "- [x] " } else { "- [ ] " }.to_owned(), 2)
                        }
                        _ => {
                            numbers[depth] += 1;
                            let marker = format!("{}. ", numbers[depth]);
                            let width = marker.len();
                            (marker, width)
                        }
                    };
                    if !matches!(item.kind, Kind::Numbered(_)) {
                        numbers[depth] = 0;
                    }
                    let indent = " ".repeat(depth * 3);
                    let text = write_runs(item);
                    let continuation = " ".repeat(width);
                    let text = text.replace('\n', &format!("\n{indent}{continuation}"));
                    lines.push(format!("{indent}{marker}{text}"));
                    index += 1;
                }
                out.push_str(&lines.join("\n"));
                continue;
            }
            Kind::Code => {
                separate(&mut out);
                let text = block.text();
                let fence = if text.contains("```") { "~~~~" } else { "```" };
                out.push_str(&format!("{fence}\n{text}\n{fence}"));
            }
            Kind::Rule => {
                separate(&mut out);
                out.push_str("---");
            }
            Kind::Cell { table, .. } => {
                let mut rows: Vec<Vec<String>> = Vec::new();
                while index < blocks.len() {
                    let Kind::Cell {
                        table: other,
                        column,
                    } = blocks[index].kind
                    else {
                        break;
                    };
                    if other != table {
                        break;
                    }
                    if column == 0 {
                        rows.push(Vec::new());
                    }
                    if let Some(row) = rows.last_mut() {
                        row.push(
                            write_runs(&blocks[index])
                                .replace('\n', " ")
                                .replace('|', "\\|"),
                        );
                    }
                    index += 1;
                }
                separate(&mut out);
                let columns = rows.first().map_or(1, Vec::len);
                let line = |cells: &[String]| format!("| {} |", cells.join(" | "));
                out.push_str(&line(&rows[0]));
                out.push('\n');
                out.push_str(&format!("|{}", " --- |".repeat(columns)));
                for row in &rows[1..] {
                    out.push('\n');
                    out.push_str(&line(row));
                }
                continue;
            }
        }
        index += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round(source: &str) -> String {
        to_markdown(&from_markdown(source))
    }

    #[test]
    fn a_note_with_every_block_comes_back_as_it_was_written() {
        let note = "# Title\n\nA paragraph with **bold**, *italic*, ~~gone~~, `code` and [a link](https://example.org).\n\n> a quote\n\n- one\n- two\n   - nested\n\n1. first\n2. second\n\n- [ ] open\n- [x] done\n\n```\nlet x = 1;\n```\n\n---\n\n| Column 1 | Column 2 |\n| --- | --- |\n| a | b |\n\nlast";
        assert_eq!(round(note), note);
    }

    #[test]
    fn blocks_are_read_with_their_kinds_and_styles() {
        let document = from_markdown("## Head\n\n- a\n   - b\n\n1. x\n\ntext **b**");
        let kinds: Vec<Kind> = document.blocks.iter().map(|block| block.kind).collect();
        assert_eq!(
            kinds,
            [
                Kind::Heading(2),
                Kind::Bullet(0),
                Kind::Bullet(1),
                Kind::Numbered(0),
                Kind::Paragraph
            ]
        );
        assert!(
            document.blocks[4]
                .runs
                .iter()
                .any(|run| run.style.bold && run.text == "b")
        );
    }

    #[test]
    fn text_that_looks_like_markup_is_escaped_and_survives() {
        let mut block = Block::plain(
            Kind::Paragraph,
            "1. not a list, *not* italic, # not a heading",
        );
        let document = Document::new(vec![block.clone()]);
        let written = to_markdown(&document);
        assert_eq!(from_markdown(&written), document, "written as {written:?}");
        block.kind = Kind::Paragraph;
        let hash = Document::new(vec![Block::plain(Kind::Paragraph, "# literal")]);
        assert_eq!(from_markdown(&to_markdown(&hash)), hash);
    }

    #[test]
    fn spaces_stay_outside_the_delimiters() {
        let mut block = Block::plain(Kind::Paragraph, "a ");
        block.insert(
            2,
            " b ",
            &Style {
                bold: true,
                ..Style::default()
            },
        );
        block.insert(5, "c", &Style::default());
        let written = to_markdown(&Document::new(vec![block]));
        assert_eq!(written, "a  **b** c");
    }

    #[test]
    fn the_anchors_and_the_doubled_heading_marker_of_an_older_note_are_repaired() {
        let document = from_markdown("# \\# Title\n\n\u{200b}\n\nbody");
        assert_eq!(document.blocks[0].kind, Kind::Heading(1));
        assert_eq!(document.blocks[0].text(), "Title");
        assert_eq!(
            document.blocks.last().map(Block::text).as_deref(),
            Some("body")
        );
    }

    #[test]
    fn an_empty_note_is_one_empty_paragraph() {
        assert!(from_markdown("").is_blank());
        assert_eq!(to_markdown(&Document::default()), "");
    }
}
