//! The rich text of a file preview: the HTML that the preview worker makes of Markdown, HTML, CSV, mail and archives
//! (`SearchPreview.qml:372-388`, `Text.RichText`).
//!
//! The worker has already cut the markup down to a handful of tags and escaped the text (`formatted_text` in
//! `preview_formats.py`): paragraphs, headings, lists, quotes, preformatted text, rules, tables and the inline tags that bold,
//! slant, underline, strike, link or set in code. [`parse`] reads that subset into [`Block`]s and [`rich_text`] draws them. Anything
//! else is dropped with its tags and its text stays.

use freya::prelude::*;

use crate::typography::mono_family;

/// A run of text with one style.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RichSpan {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub code: bool,
    pub link: bool,
    /// Smaller text, raised (`sup`) or lowered (`sub`): drawn smaller, since the text engine has no baseline shift.
    pub small: bool,
}

/// One cell of a table.
#[derive(Clone, Debug, PartialEq)]
pub struct RichCell {
    pub header: bool,
    pub spans: Vec<RichSpan>,
}

/// A block of the document.
#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    /// A paragraph, or a list item, or a heading when `heading` is 1 to 6; `indent` counts the lists and quotes it is in.
    Text {
        spans: Vec<RichSpan>,
        heading: u8,
        indent: u8,
        quote: bool,
    },
    /// Preformatted text.
    Pre {
        text: String,
        indent: u8,
        quote: bool,
    },
    Rule,
    Table(Vec<Vec<RichCell>>),
}

/// The text of a character reference, if `name` is one (`amp`, `#39`, `#x27`).
fn entity(name: &str) -> Option<char> {
    match name {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        "nbsp" => Some('\u{a0}'),
        _ => {
            let number = name.strip_prefix('#')?;
            let value = match number.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => number.parse().ok()?,
            };
            char::from_u32(value)
        }
    }
}

/// Text with its character references replaced.
fn decode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let after = &rest[at + 1..];
        match after.find(';').filter(|end| *end <= 10) {
            Some(end) => match entity(&after[..end]) {
                Some(character) => {
                    out.push(character);
                    rest = &after[end + 1..];
                }
                None => {
                    out.push('&');
                    rest = after;
                }
            },
            None => {
                out.push('&');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

enum Token<'a> {
    Text(&'a str),
    Open(String),
    Close(String),
}

fn tokens(html: &str) -> Vec<Token<'_>> {
    let mut out = Vec::new();
    let mut rest = html;
    while !rest.is_empty() {
        match rest.find('<') {
            Some(0) => match rest.find('>') {
                Some(end) => {
                    let tag = &rest[1..end];
                    let closing = tag.starts_with('/');
                    let name: String = tag
                        .trim_start_matches('/')
                        .chars()
                        .take_while(|c| !c.is_whitespace() && *c != '/')
                        .collect::<String>()
                        .to_ascii_lowercase();
                    if !name.is_empty() && !name.starts_with('!') {
                        out.push(if closing {
                            Token::Close(name)
                        } else {
                            Token::Open(name)
                        });
                    }
                    rest = &rest[end + 1..];
                }
                None => {
                    out.push(Token::Text(rest));
                    rest = "";
                }
            },
            Some(at) => {
                out.push(Token::Text(&rest[..at]));
                rest = &rest[at..];
            }
            None => {
                out.push(Token::Text(rest));
                rest = "";
            }
        }
    }
    out
}

#[derive(Default)]
struct Reader {
    blocks: Vec<Block>,
    spans: Vec<RichSpan>,
    bold: u32,
    italic: u32,
    underline: u32,
    strike: u32,
    code: u32,
    link: u32,
    small: u32,
    /// The lists a tag is in: `Some(n)` counts an ordered one.
    lists: Vec<Option<u32>>,
    quotes: u8,
    heading: u8,
    pre: bool,
    pre_text: String,
    table: Option<Vec<Vec<RichCell>>>,
    cell: Option<bool>,
    /// The inline runs the table's cell interrupted.
    held: Vec<RichSpan>,
}

impl Reader {
    fn indent(&self) -> u8 {
        self.lists.len() as u8 + self.quotes
    }

    fn push_text(&mut self, text: &str) {
        let text = decode(text);
        if self.pre {
            self.pre_text.push_str(&text);
            return;
        }
        let mut collapsed = String::with_capacity(text.len());
        let mut space = self
            .spans
            .last()
            .is_none_or(|span| span.text.ends_with(' ') || span.text.ends_with('\n'));
        for character in text.chars() {
            if character.is_whitespace() && character != '\u{a0}' {
                if !space {
                    collapsed.push(' ');
                }
                space = true;
            } else {
                collapsed.push(character);
                space = false;
            }
        }
        if collapsed.is_empty() {
            return;
        }
        self.spans.push(RichSpan {
            text: collapsed,
            bold: self.bold > 0 || self.heading > 0 || self.cell == Some(true),
            italic: self.italic > 0,
            underline: self.underline > 0 || self.link > 0,
            strike: self.strike > 0,
            code: self.code > 0,
            link: self.link > 0,
            small: self.small > 0,
        });
    }

    /// Ends the block that is being read.
    fn flush(&mut self) {
        if self.pre {
            return;
        }
        if self.cell.is_some() {
            return;
        }
        while self
            .spans
            .last()
            .is_some_and(|span| span.text.trim_end().is_empty())
        {
            self.spans.pop();
        }
        if let Some(last) = self.spans.last_mut() {
            last.text = last.text.trim_end().to_owned();
        }
        if self.spans.is_empty() {
            return;
        }
        self.blocks.push(Block::Text {
            spans: std::mem::take(&mut self.spans),
            heading: self.heading,
            indent: self.indent(),
            quote: self.quotes > 0,
        });
    }

    fn open(&mut self, tag: &str) {
        match tag {
            "b" | "strong" => self.bold += 1,
            "i" | "em" => self.italic += 1,
            "u" => self.underline += 1,
            "s" => self.strike += 1,
            "code" => self.code += 1,
            "a" => self.link += 1,
            "sup" | "sub" => self.small += 1,
            "br" => {
                if let Some(last) = self.spans.last_mut() {
                    last.text.push('\n');
                }
            }
            "hr" => {
                self.flush();
                self.blocks.push(Block::Rule);
            }
            "p" | "div" => self.flush(),
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                self.flush();
                self.heading = tag.as_bytes()[1] - b'0';
            }
            "ul" => {
                self.flush();
                self.lists.push(None);
            }
            "ol" => {
                self.flush();
                self.lists.push(Some(0));
            }
            "li" => {
                self.flush();
                let marker = match self.lists.last_mut() {
                    Some(Some(count)) => {
                        *count += 1;
                        format!("{count}. ")
                    }
                    _ => "• ".to_owned(),
                };
                self.spans.push(RichSpan {
                    text: marker,
                    ..RichSpan::default()
                });
            }
            "blockquote" => {
                self.flush();
                self.quotes += 1;
            }
            "pre" => {
                self.flush();
                self.pre = true;
                self.pre_text.clear();
            }
            "table" => {
                self.flush();
                self.table = Some(Vec::new());
            }
            "tr" => {
                if let Some(table) = &mut self.table {
                    table.push(Vec::new());
                }
            }
            "td" | "th" => {
                if self.table.is_some() {
                    self.held = std::mem::take(&mut self.spans);
                    self.cell = Some(tag == "th");
                }
            }
            _ => {}
        }
    }

    fn close(&mut self, tag: &str) {
        match tag {
            "b" | "strong" => self.bold = self.bold.saturating_sub(1),
            "i" | "em" => self.italic = self.italic.saturating_sub(1),
            "u" => self.underline = self.underline.saturating_sub(1),
            "s" => self.strike = self.strike.saturating_sub(1),
            "code" => self.code = self.code.saturating_sub(1),
            "a" => self.link = self.link.saturating_sub(1),
            "sup" | "sub" => self.small = self.small.saturating_sub(1),
            "p" | "div" | "li" => self.flush(),
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                self.flush();
                self.heading = 0;
            }
            "ul" | "ol" => {
                self.flush();
                self.lists.pop();
            }
            "blockquote" => {
                self.flush();
                self.quotes = self.quotes.saturating_sub(1);
            }
            "pre" => {
                self.pre = false;
                let text = std::mem::take(&mut self.pre_text);
                let text = text.trim_matches('\n').to_owned();
                if !text.is_empty() {
                    self.blocks.push(Block::Pre {
                        text,
                        indent: self.indent(),
                        quote: self.quotes > 0,
                    });
                }
            }
            "td" | "th" => {
                if let Some(header) = self.cell.take() {
                    let spans = std::mem::replace(&mut self.spans, std::mem::take(&mut self.held));
                    if let Some(row) = self.table.as_mut().and_then(|table| table.last_mut()) {
                        row.push(RichCell { header, spans });
                    }
                }
            }
            "table" => {
                if let Some(rows) = self.table.take()
                    && !rows.is_empty()
                {
                    self.blocks.push(Block::Table(rows));
                }
            }
            _ => {}
        }
    }
}

/// Reads the worker's HTML into blocks.
pub fn parse(html: &str) -> Vec<Block> {
    let mut reader = Reader::default();
    for token in tokens(html) {
        match token {
            Token::Text(text) => reader.push_text(text),
            Token::Open(tag) => reader.open(&tag),
            Token::Close(tag) => reader.close(&tag),
        }
    }
    reader.flush();
    reader.blocks
}

/// The size a heading of `level` has, in ems (the browser's own).
fn heading_scale(level: u8) -> f32 {
    match level {
        1 => 2.0,
        2 => 1.5,
        3 => 1.17,
        5 => 0.83,
        6 => 0.67,
        _ => 1.0,
    }
}

fn span_of(run: &RichSpan, size: f32, ink: Color, link: Color) -> Span<'static> {
    let mut span = Span::new(run.text.clone())
        .color(if run.link { link } else { ink })
        .font_size(if run.small { size * 0.8 } else { size });
    if run.bold {
        span = span.font_weight(FontWeight::BOLD);
    }
    if run.italic {
        span = span.font_slant(FontSlant::Italic);
    }
    if run.underline {
        span = span.text_decoration(TextDecoration::Underline);
    } else if run.strike {
        span = span.text_decoration(TextDecoration::LineThrough);
    }
    if run.code {
        span = span.font_family(mono_family());
    }
    span
}

fn paragraph_of(spans: &[RichSpan], size: f32, ink: Color, link: Color) -> Paragraph {
    paragraph()
        .width(Size::fill())
        .color(ink)
        .font_size(size)
        .spans_iter(spans.iter().map(|run| span_of(run, size, ink, link)))
}

/// A block indented by `indent` lists and quotes (20 px each), with a 2 px bar at its left when it is quoted.
fn quoted(content: Element, indent: u8, quote: bool, top: f32, rule: Color) -> Element {
    let row = rect()
        .width(Size::fill())
        .direction(Direction::Horizontal)
        .padding(Gaps::new(top, 0.0, 0.0, f32::from(indent) * 20.0));
    if quote {
        return row
            .child(
                rect()
                    .width(Size::px(2.0))
                    .height(Size::fill())
                    .background(rule),
            )
            .child(rect().width(Size::px(8.0)))
            .child(rect().width(Size::flex(1.0)).child(content))
            .into_element();
    }
    row.child(rect().width(Size::flex(1.0)).child(content))
        .into_element()
}

/// What the preview shows for the worker's HTML: blocks one under the other, `size` px text in `ink`, links in `link`.
pub fn rich_text(html: &str, size: f32, ink: Color, link: Color, rule: Color) -> Element {
    let blocks = parse(html);
    let element = |block: &Block| -> Element {
        match block {
            Block::Text {
                spans,
                heading,
                indent,
                quote,
            } => {
                let scale = if *heading > 0 {
                    heading_scale(*heading)
                } else {
                    1.0
                };
                let top = if *heading > 0 { 6.0 } else { 0.0 };
                quoted(
                    paragraph_of(spans, size * scale, ink, link).into_element(),
                    *indent,
                    *quote,
                    top,
                    rule,
                )
            }
            Block::Pre {
                text,
                indent,
                quote,
            } => quoted(
                paragraph()
                    .width(Size::fill())
                    .color(ink)
                    .font_size(size * 0.92)
                    .font_family(mono_family())
                    .span(text.clone())
                    .into_element(),
                *indent,
                *quote,
                0.0,
                rule,
            ),
            Block::Rule => rect()
                .width(Size::fill())
                .height(Size::px(1.0))
                .background(rule)
                .into_element(),
            Block::Table(rows) => rect()
                .width(Size::fill())
                .direction(Direction::Vertical)
                .spacing(8.0)
                .children(rows.iter().map(|cells| {
                    rect()
                        .width(Size::fill())
                        .direction(Direction::Horizontal)
                        .spacing(8.0)
                        .children(cells.iter().map(|cell| {
                            rect()
                                .width(Size::flex(1.0))
                                .child(paragraph_of(&cell.spans, size, ink, link))
                                .into_element()
                        }))
                        .into_element()
                }))
                .into_element(),
        }
    };
    rect()
        .width(Size::fill())
        .direction(Direction::Vertical)
        .spacing(8.0)
        .children(blocks.iter().map(element))
        .into_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(blocks: &[Block]) -> Vec<String> {
        blocks
            .iter()
            .map(|block| match block {
                Block::Text { spans, .. } => spans.iter().map(|span| span.text.as_str()).collect(),
                Block::Pre { text, .. } => text.clone(),
                Block::Rule => "---".to_owned(),
                Block::Table(rows) => rows
                    .iter()
                    .map(|row| {
                        row.iter()
                            .map(|cell| {
                                cell.spans
                                    .iter()
                                    .map(|span| span.text.as_str())
                                    .collect::<String>()
                            })
                            .collect::<Vec<_>>()
                            .join("|")
                    })
                    .collect::<Vec<_>>()
                    .join("/"),
            })
            .collect()
    }

    #[test]
    fn headings_paragraphs_and_inline_styles_are_read_with_their_entities() {
        let blocks = parse(
            "<h1>Title &amp; more</h1><p>One <strong>two</strong> <em>three</em> &#39;x&#x27;</p>",
        );
        assert_eq!(texts(&blocks), ["Title & more", "One two three 'x'"]);
        let Block::Text { heading, spans, .. } = &blocks[0] else {
            panic!("a heading");
        };
        assert_eq!(*heading, 1);
        assert!(spans[0].bold, "a heading is bold");
        let Block::Text { spans, .. } = &blocks[1] else {
            panic!("a paragraph");
        };
        assert!(spans.iter().any(|span| span.bold && span.text == "two"));
        assert!(spans.iter().any(|span| span.italic && span.text == "three"));
    }

    #[test]
    fn lists_number_and_indent_and_a_quote_marks_its_blocks() {
        let blocks = parse(
            "<ul><li>a</li><li>b<ol><li>c</li></ol></li></ul><blockquote><p>q</p></blockquote>",
        );
        assert_eq!(texts(&blocks), ["• a", "• b", "1. c", "q"]);
        let indents: Vec<u8> = blocks
            .iter()
            .filter_map(|block| match block {
                Block::Text { indent, .. } => Some(*indent),
                _ => None,
            })
            .collect();
        assert_eq!(indents, [1, 1, 2, 1]);
        assert!(matches!(blocks[3], Block::Text { quote: true, .. }));
    }

    #[test]
    fn preformatted_text_keeps_its_lines_and_a_table_keeps_its_cells() {
        let blocks = parse(
            "<pre>a\n  b</pre><table><tr><th>x</th><th>y</th></tr><tr><td>1</td><td>2 &lt; 3</td></tr></table><hr>",
        );
        assert_eq!(texts(&blocks), ["a\n  b", "x|y/1|2 < 3", "---"]);
        let Block::Table(rows) = &blocks[1] else {
            panic!("a table");
        };
        assert!(rows[0][0].header && !rows[1][0].header);
    }

    #[test]
    fn unknown_tags_go_and_their_text_stays() {
        assert_eq!(
            texts(&parse("<custom>kept</custom> <a href=\"x\">link</a>")),
            ["kept link"]
        );
        assert_eq!(
            decode("a &amp;lt; b &unknown; c & d"),
            "a &lt; b &unknown; c & d"
        );
    }
}
