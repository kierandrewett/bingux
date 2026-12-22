//! The document of the rich text editor: a list of blocks, each a kind and runs of styled text.
//!
//! A block is a paragraph, a heading, a quote, an item of a list, a code block, a rule, or a cell of a table. Text is
//! addressed in characters from the start of its block ([`Pos`]); a line break inside a block (Shift+Enter) is a `\n`
//! character. Nothing in the model knows about layout: moving up a line and the position under a pointer are the view's
//! (it asks the text engine), and it tells the model where the caret goes.

use unicode_segmentation::UnicodeSegmentation;

/// How a run of text is set.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Style {
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub code: bool,
    /// The address the text links to.
    pub link: Option<String>,
    /// The run is the description of an image: the address is the image's.
    pub image: bool,
}

impl Style {
    /// The same style with no link: what text typed after a link is set in.
    pub fn without_link(&self) -> Self {
        Self {
            link: None,
            image: false,
            ..self.clone()
        }
    }
}

/// One of the toggles of [`Style`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    Bold,
    Italic,
    Strike,
    Code,
}

impl Mark {
    pub(crate) fn get(self, style: &Style) -> bool {
        match self {
            Self::Bold => style.bold,
            Self::Italic => style.italic,
            Self::Strike => style.strike,
            Self::Code => style.code,
        }
    }

    pub(crate) fn set(self, style: &mut Style, on: bool) {
        match self {
            Self::Bold => style.bold = on,
            Self::Italic => style.italic = on,
            Self::Strike => style.strike = on,
            Self::Code => style.code = on,
        }
    }
}

/// Text in one style.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    pub text: String,
    pub style: Style,
}

/// What a block is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Paragraph,
    /// A heading of level 1 to 6.
    Heading(u8),
    Quote,
    /// An item of a bulleted list, nested `depth` lists deep (0 is the outermost).
    Bullet(u8),
    /// An item of a numbered list. The number is the item's place among the numbered items of its depth that follow each
    /// other.
    Numbered(u8),
    /// An item of a list of tasks.
    Task {
        depth: u8,
        done: bool,
    },
    /// Literal text, line breaks included, in a monospace face.
    Code,
    /// A horizontal rule: it has no text.
    Rule,
    /// A cell of a table. The cells of one table are consecutive blocks with the same `table`; a row is the cells from one
    /// of column 0 to the next, and the first row is the header.
    Cell {
        table: u32,
        column: u8,
    },
}

impl Kind {
    /// An item of any list.
    pub fn is_list(self) -> bool {
        matches!(
            self,
            Self::Bullet(_) | Self::Numbered(_) | Self::Task { .. }
        )
    }

    /// How deep a list item is nested; 0 for any other block.
    pub fn depth(self) -> u8 {
        match self {
            Self::Bullet(depth) | Self::Numbered(depth) | Self::Task { depth, .. } => depth,
            _ => 0,
        }
    }

    /// The same kind of item nested `depth` deep.
    pub(crate) fn with_depth(self, depth: u8) -> Self {
        match self {
            Self::Bullet(_) => Self::Bullet(depth),
            Self::Numbered(_) => Self::Numbered(depth),
            Self::Task { done, .. } => Self::Task { depth, done },
            other => other,
        }
    }

    /// A block of this kind has text a caret can be in.
    pub fn has_text(self) -> bool {
        !matches!(self, Self::Rule)
    }
}

/// A paragraph-sized piece of the document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    pub kind: Kind,
    pub runs: Vec<Run>,
}

/// What a character is to a word movement: 1 for a letter, a digit, `_` or a combining mark, 0 for a blank, 2 for the rest.
fn class_of(character: char) -> u8 {
    let combining = matches!(character, '\u{300}'..='\u{36f}' | '\u{1ab0}'..='\u{1aff}' | '\u{1dc0}'..='\u{1dff}' | '\u{20d0}'..='\u{20ff}' | '\u{fe20}'..='\u{fe2f}');
    if character.is_alphanumeric() || character == '_' || combining {
        1
    } else if character.is_whitespace() {
        0
    } else {
        2
    }
}

/// The byte offset of the character `chars` characters in.
pub(crate) fn byte_of(text: &str, chars: usize) -> usize {
    text.char_indices()
        .nth(chars)
        .map_or(text.len(), |(byte, _)| byte)
}

impl Block {
    pub fn new(kind: Kind) -> Self {
        Self {
            kind,
            runs: Vec::new(),
        }
    }

    /// A block of `kind` holding `text` in the plain style.
    pub fn plain(kind: Kind, text: &str) -> Self {
        let mut block = Self::new(kind);
        block.insert(0, text, &Style::default());
        block
    }

    /// The block's length in characters.
    pub fn len(&self) -> usize {
        self.runs.iter().map(|run| run.text.chars().count()).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.runs.iter().all(|run| run.text.is_empty())
    }

    /// The block's text with its styles left off.
    pub fn text(&self) -> String {
        self.runs.iter().map(|run| run.text.as_str()).collect()
    }

    /// The characters `from` to `to` of the text.
    pub fn text_in(&self, from: usize, to: usize) -> String {
        self.text()
            .chars()
            .skip(from)
            .take(to.saturating_sub(from))
            .collect()
    }

    /// The style a character typed at `offset` takes: that of the character before it, or of the first when there is none.
    pub fn style_at(&self, offset: usize) -> Style {
        let mut seen = 0;
        let mut first = None;
        for run in &self.runs {
            let count = run.text.chars().count();
            if first.is_none() && count > 0 {
                first = Some(run.style.clone());
            }
            seen += count;
            if offset > 0 && seen >= offset {
                return run.style.clone();
            }
        }
        first.unwrap_or_default()
    }

    /// Whether the characters `from` to `to` all have `mark`. An empty range has it when the style at the caret does.
    pub fn all_marked(&self, from: usize, to: usize, mark: Mark) -> bool {
        if from >= to {
            return mark.get(&self.style_at(from));
        }
        let mut seen = 0;
        for run in &self.runs {
            let count = run.text.chars().count();
            let (start, end) = (seen, seen + count);
            seen = end;
            if count > 0 && start < to && end > from && !mark.get(&run.style) {
                return false;
            }
        }
        true
    }

    fn normalise(&mut self) {
        self.runs.retain(|run| !run.text.is_empty());
        let mut merged: Vec<Run> = Vec::with_capacity(self.runs.len());
        for run in self.runs.drain(..) {
            match merged.last_mut() {
                Some(last) if last.style == run.style => last.text.push_str(&run.text),
                _ => merged.push(run),
            }
        }
        self.runs = merged;
    }

    /// Splits the runs at the character `offset`, so that a run ends there; returns the index of the run that starts there.
    fn cut(&mut self, offset: usize) -> usize {
        let mut seen = 0;
        for index in 0..self.runs.len() {
            let count = self.runs[index].text.chars().count();
            if seen == offset {
                return index;
            }
            if offset < seen + count {
                let at = byte_of(&self.runs[index].text, offset - seen);
                let tail = self.runs[index].text.split_off(at);
                let style = self.runs[index].style.clone();
                self.runs.insert(index + 1, Run { text: tail, style });
                return index + 1;
            }
            seen += count;
        }
        self.runs.len()
    }

    /// Inserts `text` at the character `offset` in `style`.
    pub fn insert(&mut self, offset: usize, text: &str, style: &Style) {
        if text.is_empty() {
            return;
        }
        let at = self.cut(offset);
        self.runs.insert(
            at,
            Run {
                text: text.to_owned(),
                style: style.clone(),
            },
        );
        self.normalise();
    }

    /// Inserts whole runs at the character `offset`.
    pub fn insert_runs(&mut self, offset: usize, runs: Vec<Run>) {
        let at = self.cut(offset);
        for (index, run) in runs.into_iter().enumerate() {
            self.runs.insert(at + index, run);
        }
        self.normalise();
    }

    /// Deletes the characters `from` to `to`.
    pub fn delete(&mut self, from: usize, to: usize) {
        if from >= to {
            return;
        }
        let start = self.cut(from);
        let end = self.cut(to);
        self.runs.drain(start..end.max(start));
        self.normalise();
    }

    /// The runs of the characters `from` to `to`.
    pub fn slice(&self, from: usize, to: usize) -> Vec<Run> {
        let mut copy = self.clone();
        copy.delete(to.min(copy.len()), copy.len());
        copy.delete(0, from.min(copy.len()));
        copy.runs
    }

    /// Cuts the block at `offset` and returns what came after it.
    pub fn split_off(&mut self, offset: usize) -> Vec<Run> {
        let at = self.cut(offset);
        let tail = self.runs.split_off(at);
        self.normalise();
        tail
    }

    /// Sets the style of the characters `from` to `to` with `change`.
    pub fn restyle(&mut self, from: usize, to: usize, change: impl Fn(&mut Style)) {
        if from >= to {
            return;
        }
        let start = self.cut(from);
        let end = self.cut(to);
        for run in &mut self.runs[start..end.max(start)] {
            change(&mut run.style);
        }
        self.normalise();
    }

    /// The offset of the grapheme boundary before `offset`.
    pub fn previous_boundary(&self, offset: usize) -> usize {
        let text = self.text();
        let mut seen = 0;
        let mut found = 0;
        for grapheme in text.graphemes(true) {
            if seen >= offset {
                break;
            }
            found = seen;
            seen += grapheme.chars().count();
        }
        if seen < offset { seen } else { found }
    }

    /// The offset of the grapheme boundary after `offset`.
    pub fn next_boundary(&self, offset: usize) -> usize {
        let text = self.text();
        let mut seen = 0;
        for grapheme in text.graphemes(true) {
            seen += grapheme.chars().count();
            if seen > offset {
                return seen;
            }
        }
        self.len()
    }

    /// The offset a word movement from `offset` ends at: the start of the word before it, or the end of the word after it.
    pub fn word_boundary(&self, offset: usize, backward: bool) -> usize {
        let chars: Vec<char> = self.text().chars().collect();
        let mut at = offset.min(chars.len());
        if backward {
            while at > 0 && class_of(chars[at - 1]) == 0 {
                at -= 1;
            }
            if at > 0 {
                let kind = class_of(chars[at - 1]);
                while at > 0 && class_of(chars[at - 1]) == kind {
                    at -= 1;
                }
            }
        } else {
            while at < chars.len() && class_of(chars[at]) == 0 {
                at += 1;
            }
            if at < chars.len() {
                let kind = class_of(chars[at]);
                while at < chars.len() && class_of(chars[at]) == kind {
                    at += 1;
                }
            }
        }
        at
    }

    /// The word at `offset`: its first and last character offsets; the blank run when there is no word.
    pub fn word_at(&self, offset: usize) -> (usize, usize) {
        let chars: Vec<char> = self.text().chars().collect();
        if chars.is_empty() {
            return (0, 0);
        }
        let at = offset.min(chars.len() - 1);
        let kind = class_of(chars[at]);
        let mut first = at;
        while first > 0 && class_of(chars[first - 1]) == kind {
            first -= 1;
        }
        let mut last = at + 1;
        while last < chars.len() && class_of(chars[last]) == kind {
            last += 1;
        }
        (first, last)
    }
}

/// The whole note.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Document {
    pub blocks: Vec<Block>,
}

impl Default for Document {
    fn default() -> Self {
        Self {
            blocks: vec![Block::new(Kind::Paragraph)],
        }
    }
}

impl Document {
    /// A document with at least one block.
    pub fn new(mut blocks: Vec<Block>) -> Self {
        if blocks.is_empty() {
            blocks.push(Block::new(Kind::Paragraph));
        }
        Self { blocks }
    }

    /// The document has no text at all.
    pub fn is_blank(&self) -> bool {
        self.blocks.len() == 1
            && self.blocks[0].kind == Kind::Paragraph
            && self.blocks[0].is_empty()
    }

    /// The number of the numbered item at `index`, counting the items of its depth that follow each other.
    pub fn number_of(&self, index: usize) -> usize {
        let Kind::Numbered(depth) = self.blocks[index].kind else {
            return 0;
        };
        let mut number = 1;
        for before in self.blocks[..index].iter().rev() {
            match before.kind {
                Kind::Numbered(other) if other == depth => number += 1,
                Kind::Numbered(other) if other > depth => {}
                Kind::Bullet(other) | Kind::Task { depth: other, .. } if other > depth => {}
                _ => break,
            }
        }
        number
    }
}

/// A place in the document: a block, and a character offset in it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Pos {
    pub block: usize,
    pub offset: usize,
}

impl Pos {
    pub fn new(block: usize, offset: usize) -> Self {
        Self { block, offset }
    }
}

/// What is selected: from `anchor` to `head`, which is where the caret is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    pub anchor: Pos,
    pub head: Pos,
}

impl Selection {
    pub fn caret(at: Pos) -> Self {
        Self {
            anchor: at,
            head: at,
        }
    }

    pub fn is_empty(self) -> bool {
        self.anchor == self.head
    }

    pub fn start(self) -> Pos {
        self.anchor.min(self.head)
    }

    pub fn end(self) -> Pos {
        self.anchor.max(self.head)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bold() -> Style {
        Style {
            bold: true,
            ..Style::default()
        }
    }

    #[test]
    fn text_is_inserted_and_deleted_by_characters_and_runs_merge_by_style() {
        let mut block = Block::plain(Kind::Paragraph, "héllo wörld");
        assert_eq!(block.len(), 11);
        block.insert(6, "big ", &bold());
        assert_eq!(block.text(), "héllo big wörld");
        assert_eq!(block.runs.len(), 3);
        block.delete(6, 10);
        assert_eq!(block.text(), "héllo wörld");
        assert_eq!(block.runs.len(), 1, "the runs around the cut are one again");
        block.insert(0, "x", &Style::default());
        assert_eq!(block.runs.len(), 1);
    }

    #[test]
    fn restyling_splits_runs_and_the_style_at_a_caret_is_the_one_before_it() {
        let mut block = Block::plain(Kind::Paragraph, "abcdef");
        block.restyle(2, 4, |style| style.bold = true);
        assert_eq!(
            block
                .runs
                .iter()
                .map(|run| run.text.as_str())
                .collect::<Vec<_>>(),
            ["ab", "cd", "ef"]
        );
        assert!(block.style_at(3).bold);
        assert!(block.style_at(4).bold, "after `d`, the caret is in bold");
        assert!(!block.style_at(2).bold, "after `b`");
        assert!(
            !block.style_at(0).bold,
            "at the start: the first character's style"
        );
        assert!(block.all_marked(2, 4, Mark::Bold));
        assert!(!block.all_marked(1, 4, Mark::Bold));
    }

    #[test]
    fn splitting_a_block_keeps_the_styles_of_both_halves() {
        let mut block = Block::plain(Kind::Paragraph, "ab");
        block.insert(2, "cd", &bold());
        let tail = block.split_off(3);
        assert_eq!(block.text(), "abc");
        assert_eq!(
            tail.iter().map(|run| run.text.as_str()).collect::<String>(),
            "d"
        );
        assert!(tail[0].style.bold);
        assert!(block.runs[1].style.bold);
    }

    #[test]
    fn graphemes_and_words_are_the_units_of_a_move() {
        let block = Block::plain(Kind::Paragraph, "ae\u{301}x foo-bar  baz");
        // `e` and its accent are one grapheme.
        assert_eq!(block.next_boundary(1), 3);
        assert_eq!(block.previous_boundary(3), 1);
        assert_eq!(block.word_boundary(0, false), 4);
        assert_eq!(block.word_boundary(4, false), 8);
        assert_eq!(block.word_boundary(8, true), 5);
        assert_eq!(block.word_boundary(5, true), 0);
        assert_eq!(block.word_at(6), (5, 8));
    }

    #[test]
    fn a_numbered_item_counts_the_items_of_its_depth_before_it() {
        let document = Document::new(vec![
            Block::plain(Kind::Numbered(0), "a"),
            Block::plain(Kind::Numbered(1), "a.a"),
            Block::plain(Kind::Numbered(1), "a.b"),
            Block::plain(Kind::Numbered(0), "b"),
            Block::plain(Kind::Paragraph, "break"),
            Block::plain(Kind::Numbered(0), "c"),
        ]);
        let numbers: Vec<usize> = (0..6).map(|index| document.number_of(index)).collect();
        assert_eq!(numbers, [1, 1, 2, 2, 0, 1]);
    }
}
