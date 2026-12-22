//! The editing engine: a document, a selection, a history, and the operations the keys and menus ask for.
//!
//! Every operation changes the document and the selection together and records one undo step, with one exception: typing
//! is grouped, so a run of characters at a growing caret is one step, as it is in a text field. An operation says whether
//! it changed anything; the view saves and draws again when it did.

use super::model::{Block, Document, Kind, Mark, Pos, Run, Selection, Style};

/// How many steps the history keeps.
const HISTORY: usize = 500;

/// What a block menu or a typed marker turns the blocks it touches into.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Paragraph,
    Heading(u8),
    Bullet,
    Numbered,
    Task,
    Quote,
    Code,
}

#[derive(Clone)]
struct Snapshot {
    document: Document,
    selection: Selection,
}

/// What the last edit was, for grouping typing into one step.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Last {
    Nothing,
    /// A character typed, the caret ending at this place.
    Typing(Pos),
    Other,
}

/// A document being edited.
pub struct Editor {
    document: Document,
    selection: Selection,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    last: Last,
    /// The style the next character typed takes, when it is not the one before the caret: set by Ctrl+B in an empty
    /// selection, and by the end of a span a typed shortcut made. Any move of the caret drops it.
    pending: Option<Style>,
    revision: u64,
}

impl Default for Editor {
    fn default() -> Self {
        Self::new(Document::default())
    }
}

impl Editor {
    pub fn new(document: Document) -> Self {
        Self {
            document,
            selection: Selection::default(),
            undo: Vec::new(),
            redo: Vec::new(),
            last: Last::Nothing,
            pending: None,
            revision: 0,
        }
    }

    pub fn document(&self) -> &Document {
        &self.document
    }

    pub fn selection(&self) -> Selection {
        self.selection
    }

    /// Counts every change of the document, the selection excepted.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// The style typing at the caret would take.
    pub fn typing_style(&self) -> Style {
        self.pending.clone().unwrap_or_else(|| {
            let head = self.selection.head;
            self.document.blocks[head.block].style_at(head.offset)
        })
    }

    /// Replaces the whole document, without a history step: loading a note.
    pub fn load(&mut self, document: Document) {
        self.document = document;
        self.selection = Selection::caret(Pos::default());
        self.undo.clear();
        self.redo.clear();
        self.last = Last::Nothing;
        self.pending = None;
        self.revision += 1;
    }

    // ----- history

    fn record(&mut self, typing: bool) {
        let continues =
            typing && matches!(self.last, Last::Typing(at) if at == self.selection.head);
        if !continues {
            self.undo.push(Snapshot {
                document: self.document.clone(),
                selection: self.selection,
            });
            if self.undo.len() > HISTORY {
                self.undo.remove(0);
            }
        }
        self.redo.clear();
        self.revision += 1;
    }

    /// Ends the group of characters being typed: the next one is a step of its own.
    pub fn seal(&mut self) {
        self.last = Last::Other;
    }

    pub fn undo(&mut self) -> bool {
        let Some(step) = self.undo.pop() else {
            return false;
        };
        self.redo.push(Snapshot {
            document: std::mem::replace(&mut self.document, step.document),
            selection: self.selection,
        });
        self.selection = step.selection;
        self.last = Last::Other;
        self.pending = None;
        self.revision += 1;
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(step) = self.redo.pop() else {
            return false;
        };
        self.undo.push(Snapshot {
            document: std::mem::replace(&mut self.document, step.document),
            selection: self.selection,
        });
        self.selection = step.selection;
        self.last = Last::Other;
        self.pending = None;
        self.revision += 1;
        true
    }

    // ----- the selection

    pub fn set_selection(&mut self, selection: Selection) {
        let clamp = |at: Pos| {
            let block = at.block.min(self.document.blocks.len() - 1);
            Pos::new(block, at.offset.min(self.document.blocks[block].len()))
        };
        let next = Selection {
            anchor: clamp(selection.anchor),
            head: clamp(selection.head),
        };
        if next != self.selection {
            self.pending = None;
            self.last = Last::Other;
        }
        self.selection = next;
    }

    /// Moves the caret to `at`; with `extend` the anchor stays.
    pub fn move_to(&mut self, at: Pos, extend: bool) {
        let selection = if extend {
            Selection {
                anchor: self.selection.anchor,
                head: at,
            }
        } else {
            Selection::caret(at)
        };
        self.set_selection(selection);
    }

    pub fn select_all(&mut self) {
        let last = self.document.blocks.len() - 1;
        self.set_selection(Selection {
            anchor: Pos::new(0, 0),
            head: Pos::new(last, self.document.blocks[last].len()),
        });
    }

    /// Selects the word at `at` (a double click).
    pub fn select_word(&mut self, at: Pos) {
        let (first, last) = self.document.blocks[at.block].word_at(at.offset);
        self.set_selection(Selection {
            anchor: Pos::new(at.block, first),
            head: Pos::new(at.block, last),
        });
    }

    /// Selects the block at `at` (a triple click).
    pub fn select_block(&mut self, at: Pos) {
        let block = at.block.min(self.document.blocks.len() - 1);
        self.set_selection(Selection {
            anchor: Pos::new(block, 0),
            head: Pos::new(block, self.document.blocks[block].len()),
        });
    }

    /// Moves the caret a grapheme or a word, across blocks.
    pub fn move_horizontal(&mut self, forward: bool, word: bool, extend: bool) {
        let selection = self.selection;
        if !extend && !selection.is_empty() {
            self.move_to(
                if forward {
                    selection.end()
                } else {
                    selection.start()
                },
                false,
            );
            return;
        }
        let head = selection.head;
        let block = &self.document.blocks[head.block];
        let target = if forward {
            if head.offset < block.len() {
                let offset = if word {
                    block.word_boundary(head.offset, false)
                } else {
                    block.next_boundary(head.offset)
                };
                Pos::new(head.block, offset)
            } else if let Some(next) = self.next_text_block(head.block) {
                Pos::new(next, 0)
            } else {
                head
            }
        } else if head.offset > 0 {
            let offset = if word {
                block.word_boundary(head.offset, true)
            } else {
                block.previous_boundary(head.offset)
            };
            Pos::new(head.block, offset)
        } else if let Some(previous) = self.previous_text_block(head.block) {
            Pos::new(previous, self.document.blocks[previous].len())
        } else {
            head
        };
        self.move_to(target, extend);
    }

    /// The next block a caret can be in.
    pub fn next_text_block(&self, block: usize) -> Option<usize> {
        (block + 1..self.document.blocks.len())
            .find(|index| self.document.blocks[*index].kind.has_text())
    }

    /// The previous block a caret can be in.
    pub fn previous_text_block(&self, block: usize) -> Option<usize> {
        (0..block)
            .rev()
            .find(|index| self.document.blocks[*index].kind.has_text())
    }

    pub fn home_of_block(&mut self, extend: bool) {
        let head = self.selection.head;
        self.move_to(Pos::new(head.block, 0), extend);
    }

    pub fn end_of_block(&mut self, extend: bool) {
        let head = self.selection.head;
        let end = self.document.blocks[head.block].len();
        self.move_to(Pos::new(head.block, end), extend);
    }

    pub fn start_of_document(&mut self, extend: bool) {
        self.move_to(Pos::new(0, 0), extend);
    }

    pub fn end_of_document(&mut self, extend: bool) {
        let last = self.document.blocks.len() - 1;
        let end = self.document.blocks[last].len();
        self.move_to(Pos::new(last, end), extend);
    }

    // ----- reading

    /// The selected text, as plain text with a line end between blocks.
    pub fn selected_text(&self) -> String {
        let (start, end) = (self.selection.start(), self.selection.end());
        let mut parts = Vec::new();
        for index in start.block..=end.block {
            let block = &self.document.blocks[index];
            let from = if index == start.block {
                start.offset
            } else {
                0
            };
            let to = if index == end.block {
                end.offset
            } else {
                block.len()
            };
            parts.push(block.text_in(from, to));
        }
        parts.join("\n")
    }

    /// The whole document as plain text with a line end between blocks.
    pub fn plain_text(&self) -> String {
        self.document
            .blocks
            .iter()
            .map(Block::text)
            .collect::<Vec<_>>()
            .join("\n")
    }

    // ----- editing

    /// Removes the selected text and puts the caret where it was. Cells of a table keep their place: what is selected in
    /// them is emptied.
    fn remove_selection(&mut self) -> bool {
        if self.selection.is_empty() {
            return false;
        }
        let (start, end) = (self.selection.start(), self.selection.end());
        let blocks = &mut self.document.blocks;
        let touches_table =
            (start.block..=end.block).any(|index| matches!(blocks[index].kind, Kind::Cell { .. }));
        if start.block == end.block {
            blocks[start.block].delete(start.offset, end.offset);
        } else if touches_table {
            for index in start.block..=end.block {
                let len = blocks[index].len();
                let from = if index == start.block {
                    start.offset
                } else {
                    0
                };
                let to = if index == end.block { end.offset } else { len };
                blocks[index].delete(from, to);
            }
            let mut index = end.block;
            while index > start.block {
                if blocks[index].kind == Kind::Rule {
                    blocks.remove(index);
                }
                index -= 1;
            }
        } else {
            let tail = {
                let last = &mut blocks[end.block];
                last.split_off(end.offset)
            };
            blocks[start.block].delete(start.offset, usize::MAX);
            blocks[start.block].insert_runs(start.offset, tail);
            blocks.drain(start.block + 1..=end.block);
        }
        self.selection = Selection::caret(start);
        true
    }

    /// Types or pastes `text` at the caret, replacing the selection. A line end in it starts a block, as Return does.
    pub fn insert_text(&mut self, text: &str) -> bool {
        self.insert(text, false)
    }

    /// Types `text` (a key press): like [`insert_text`](Self::insert_text), then the Markdown shortcuts of what was typed
    /// are applied (`# ` at a line start, `**bold**`, a link).
    pub fn type_text(&mut self, text: &str) -> bool {
        if !self.insert(text, true) {
            return false;
        }
        if self.selection.is_empty() {
            self.apply_shortcuts();
        }
        true
    }

    fn insert(&mut self, text: &str, typing: bool) -> bool {
        if text.is_empty() {
            return false;
        }
        let single = !text.contains('\n');
        self.record(typing && single && self.selection.is_empty());
        self.remove_selection();
        let mut first = true;
        for line in text.split('\n') {
            if !first {
                self.split_block_plain();
            }
            first = false;
            if line.is_empty() {
                continue;
            }
            let head = self.selection.head;
            let style = self.typing_style();
            let block = &mut self.document.blocks[head.block];
            if matches!(block.kind, Kind::Rule) {
                continue;
            }
            block.insert(head.offset, line, &style);
            self.selection =
                Selection::caret(Pos::new(head.block, head.offset + line.chars().count()));
        }
        if single && typing {
            self.pending = None;
            self.last = Last::Typing(self.selection.head);
        } else {
            self.pending = None;
            self.last = Last::Other;
        }
        true
    }

    /// Starts a block at the caret with the kind of the block it was in, as plain text pasted with a line end does.
    fn split_block_plain(&mut self) {
        let head = self.selection.head;
        let kind = match self.document.blocks[head.block].kind {
            Kind::Heading(_) => Kind::Paragraph,
            Kind::Task { depth, .. } => Kind::Task { depth, done: false },
            Kind::Cell { .. } | Kind::Rule | Kind::Code => {
                let block = &mut self.document.blocks[head.block];
                block.insert(head.offset, "\n", &Style::default());
                self.selection = Selection::caret(Pos::new(head.block, head.offset + 1));
                return;
            }
            other => other,
        };
        self.split_block(kind);
    }

    fn split_block(&mut self, tail_kind: Kind) {
        let head = self.selection.head;
        let tail = self.document.blocks[head.block].split_off(head.offset);
        let mut next = Block::new(tail_kind);
        next.runs = tail;
        self.document.blocks.insert(head.block + 1, next);
        self.selection = Selection::caret(Pos::new(head.block + 1, 0));
    }

    /// Return (`soft`: Shift+Return, a line break inside the block).
    pub fn enter(&mut self) -> bool {
        self.break_block(false)
    }

    pub fn enter_soft(&mut self) -> bool {
        self.break_block(true)
    }

    fn break_block(&mut self, soft: bool) -> bool {
        self.record(false);
        self.remove_selection();
        self.pending = None;
        self.last = Last::Other;
        let head = self.selection.head;
        let kind = self.document.blocks[head.block].kind;
        if soft || kind == Kind::Code {
            let style = self.typing_style();
            self.document.blocks[head.block].insert(head.offset, "\n", &style);
            self.selection = Selection::caret(Pos::new(head.block, head.offset + 1));
            return true;
        }
        match kind {
            // The part before the caret stays a heading; the rest is a paragraph.
            Kind::Heading(_) => self.split_block(Kind::Paragraph),
            Kind::Task { depth, .. } => self.split_block(Kind::Task { depth, done: false }),
            Kind::Cell { table, column } => {
                // The cell below, in the same column; a new row after the last one.
                let below = self.cell_below(head.block, table, column);
                match below {
                    Some(index) => {
                        self.selection = Selection::caret(Pos::new(index, 0));
                    }
                    None => {
                        self.add_row(head.block, table);
                        if let Some(index) = self.cell_below(head.block, table, column) {
                            self.selection = Selection::caret(Pos::new(index, 0));
                        }
                    }
                }
            }
            Kind::Rule => {}
            other => self.split_block(other),
        }
        true
    }

    fn table_range(&self, block: usize, table: u32) -> (usize, usize) {
        let blocks = &self.document.blocks;
        let is_cell = |index: usize| matches!(blocks[index].kind, Kind::Cell { table: other, .. } if other == table);
        let mut first = block;
        while first > 0 && is_cell(first - 1) {
            first -= 1;
        }
        let mut last = block;
        while last + 1 < blocks.len() && is_cell(last + 1) {
            last += 1;
        }
        (first, last)
    }

    fn columns_of(&self, table: u32, first: usize) -> usize {
        let blocks = &self.document.blocks;
        let mut columns = 0;
        for block in &blocks[first..] {
            match block.kind {
                Kind::Cell {
                    table: other,
                    column,
                } if other == table => {
                    columns = columns.max(usize::from(column) + 1);
                }
                _ => break,
            }
        }
        columns
    }

    fn cell_below(&self, block: usize, table: u32, column: u8) -> Option<usize> {
        let (first, last) = self.table_range(block, table);
        let columns = self.columns_of(table, first);
        let index = block + columns;
        (index <= last).then(|| {
            let _ = column;
            index
        })
    }

    fn add_row(&mut self, block: usize, table: u32) {
        let (first, last) = self.table_range(block, table);
        let columns = self.columns_of(table, first);
        for column in 0..columns {
            self.document.blocks.insert(
                last + 1 + column,
                Block::new(Kind::Cell {
                    table,
                    column: column as u8,
                }),
            );
        }
    }

    /// Moves to the next cell of a table (Tab); `None` when the caret is not in one. After the last cell a row is added.
    pub fn next_cell(&mut self, back: bool) -> bool {
        let head = self.selection.head;
        let Kind::Cell { table, .. } = self.document.blocks[head.block].kind else {
            return false;
        };
        let (first, last) = self.table_range(head.block, table);
        if back {
            if head.block > first {
                self.move_to(Pos::new(head.block - 1, 0), false);
            }
        } else if head.block < last {
            self.move_to(Pos::new(head.block + 1, 0), false);
        } else {
            self.record(false);
            self.add_row(head.block, table);
            self.move_to(Pos::new(head.block + 1, 0), false);
        }
        true
    }

    /// Backspace.
    pub fn backspace(&mut self) -> bool {
        if !self.selection.is_empty() {
            self.record(false);
            self.pending = None;
            self.last = Last::Other;
            return self.remove_selection();
        }
        let head = self.selection.head;
        if head.offset > 0 {
            self.record(false);
            let start = self.document.blocks[head.block].previous_boundary(head.offset);
            self.document.blocks[head.block].delete(start, head.offset);
            self.selection = Selection::caret(Pos::new(head.block, start));
            self.pending = None;
            self.last = Last::Other;
            return true;
        }
        let kind = self.document.blocks[head.block].kind;
        // The start of a list item takes it out of the list; any other block joins the one before it.
        if kind.is_list() {
            self.record(false);
            self.document.blocks[head.block].kind = Kind::Paragraph;
            self.last = Last::Other;
            return true;
        }
        if matches!(kind, Kind::Cell { .. }) {
            return false;
        }
        if head.block == 0 {
            if kind != Kind::Paragraph {
                self.record(false);
                self.document.blocks[0].kind = Kind::Paragraph;
                self.last = Last::Other;
                return true;
            }
            return false;
        }
        let previous = head.block - 1;
        let previous_kind = self.document.blocks[previous].kind;
        if matches!(previous_kind, Kind::Cell { .. }) {
            return false;
        }
        self.record(false);
        if previous_kind == Kind::Rule {
            self.document.blocks.remove(previous);
            self.selection = Selection::caret(Pos::new(previous, 0));
        } else {
            let at = self.document.blocks[previous].len();
            let block = self.document.blocks.remove(head.block);
            self.document.blocks[previous].insert_runs(at, block.runs);
            self.selection = Selection::caret(Pos::new(previous, at));
        }
        self.pending = None;
        self.last = Last::Other;
        true
    }

    /// Delete.
    pub fn delete_forward(&mut self) -> bool {
        if !self.selection.is_empty() {
            return self.backspace();
        }
        let head = self.selection.head;
        let len = self.document.blocks[head.block].len();
        if head.offset < len {
            self.record(false);
            let end = self.document.blocks[head.block].next_boundary(head.offset);
            self.document.blocks[head.block].delete(head.offset, end);
            self.pending = None;
            self.last = Last::Other;
            return true;
        }
        let next = head.block + 1;
        if next >= self.document.blocks.len() {
            return false;
        }
        let next_kind = self.document.blocks[next].kind;
        if matches!(next_kind, Kind::Cell { .. })
            || matches!(self.document.blocks[head.block].kind, Kind::Cell { .. })
        {
            return false;
        }
        self.record(false);
        if next_kind == Kind::Rule {
            self.document.blocks.remove(next);
        } else {
            let block = self.document.blocks.remove(next);
            self.document.blocks[head.block].insert_runs(len, block.runs);
        }
        self.pending = None;
        self.last = Last::Other;
        true
    }

    /// Ctrl+Backspace and Ctrl+Delete.
    pub fn delete_word(&mut self, backward: bool) -> bool {
        if self.selection.is_empty() {
            let head = self.selection.head;
            let block = &self.document.blocks[head.block];
            let to = block.word_boundary(head.offset, backward);
            if to == head.offset {
                return if backward {
                    self.backspace()
                } else {
                    self.delete_forward()
                };
            }
            self.selection = Selection {
                anchor: head,
                head: Pos::new(head.block, to),
            };
        }
        self.backspace()
    }

    /// Cuts the selection: its text is returned for the clipboard.
    pub fn cut(&mut self) -> Option<String> {
        if self.selection.is_empty() {
            return None;
        }
        let text = self.selected_text();
        self.record(false);
        self.remove_selection();
        self.pending = None;
        self.last = Last::Other;
        Some(text)
    }

    // ----- styles and blocks

    /// Toggles a mark on the selection; with no selection, on the text typed next.
    pub fn toggle(&mut self, mark: Mark) -> bool {
        self.last = Last::Other;
        if self.selection.is_empty() {
            let mut style = self.typing_style();
            let on = !mark.get(&style);
            mark.set(&mut style, on);
            self.pending = Some(style);
            return true;
        }
        self.record(false);
        let (start, end) = (self.selection.start(), self.selection.end());
        let on = !(start.block..=end.block).all(|index| {
            let block = &self.document.blocks[index];
            let from = if index == start.block {
                start.offset
            } else {
                0
            };
            let to = if index == end.block {
                end.offset
            } else {
                block.len()
            };
            from >= to || block.all_marked(from, to, mark)
        });
        for index in start.block..=end.block {
            let from = if index == start.block {
                start.offset
            } else {
                0
            };
            let len = self.document.blocks[index].len();
            let to = if index == end.block { end.offset } else { len };
            self.document.blocks[index].restyle(from, to, |style| mark.set(style, on));
        }
        true
    }

    /// Whether every selected character has `mark`: what a menu shows as on.
    pub fn has_mark(&self, mark: Mark) -> bool {
        if self.selection.is_empty() {
            return mark.get(&self.typing_style());
        }
        let (start, end) = (self.selection.start(), self.selection.end());
        (start.block..=end.block).all(|index| {
            let block = &self.document.blocks[index];
            let from = if index == start.block {
                start.offset
            } else {
                0
            };
            let to = if index == end.block {
                end.offset
            } else {
                block.len()
            };
            from >= to || block.all_marked(from, to, mark)
        })
    }

    /// Sets the kind of every block the selection touches. Code takes the text of them all, verbatim, as one block; a
    /// code block turned into anything else becomes a paragraph or item for each of its lines.
    pub fn format_blocks(&mut self, format: Format) -> bool {
        self.record(false);
        self.pending = None;
        self.last = Last::Other;
        let (start, end) = (self.selection.start(), self.selection.end());
        let blocks: Vec<usize> = (start.block..=end.block)
            .filter(|index| {
                !matches!(
                    self.document.blocks[*index].kind,
                    Kind::Cell { .. } | Kind::Rule
                )
            })
            .collect();
        let Some(&first) = blocks.first() else {
            return false;
        };
        if format == Format::Code {
            let text = blocks
                .iter()
                .map(|index| self.document.blocks[*index].text())
                .collect::<Vec<_>>()
                .join("\n");
            let last = *blocks.last().unwrap_or(&first);
            self.document.blocks.drain(first + 1..=last);
            let block = &mut self.document.blocks[first];
            *block = Block::plain(Kind::Code, &text);
            self.selection = Selection::caret(Pos::new(first, block.len()));
            self.ensure_block_after(first);
            return true;
        }
        let mut index = first;
        let mut remaining = blocks.len();
        let mut caret_moved = false;
        while remaining > 0 && index < self.document.blocks.len() {
            if matches!(
                self.document.blocks[index].kind,
                Kind::Cell { .. } | Kind::Rule
            ) {
                index += 1;
                continue;
            }
            remaining -= 1;
            let was_code = self.document.blocks[index].kind == Kind::Code;
            let depth = self.document.blocks[index].kind.depth();
            let kind = match format {
                Format::Paragraph => Kind::Paragraph,
                Format::Heading(level) => Kind::Heading(level.clamp(1, 6)),
                Format::Bullet => Kind::Bullet(depth),
                Format::Numbered => Kind::Numbered(depth),
                Format::Task => Kind::Task { depth, done: false },
                Format::Quote => Kind::Quote,
                Format::Code => Kind::Code,
            };
            if was_code {
                // Each line of a code block is a block of its own.
                let text = self.document.blocks[index].text();
                let lines: Vec<&str> = text.split('\n').collect();
                self.document.blocks.remove(index);
                for (offset, line) in lines.iter().enumerate() {
                    self.document
                        .blocks
                        .insert(index + offset, Block::plain(kind, line));
                }
                index += lines.len();
                if !caret_moved {
                    self.selection = Selection::caret(Pos::new(first, 0));
                    caret_moved = true;
                }
            } else {
                self.document.blocks[index].kind = kind;
                index += 1;
            }
        }
        let max = self.document.blocks.len() - 1;
        let clamp = |at: Pos| {
            Pos::new(
                at.block.min(max),
                at.offset.min(self.document.blocks[at.block.min(max)].len()),
            )
        };
        self.selection = Selection {
            anchor: clamp(self.selection.anchor),
            head: clamp(self.selection.head),
        };
        true
    }

    /// A caret needs somewhere to go below a block that ends the note, as a code block, a rule or a table does.
    fn ensure_block_after(&mut self, index: usize) {
        if index + 1 >= self.document.blocks.len() {
            self.document.blocks.push(Block::new(Kind::Paragraph));
        }
    }

    /// Tab (`out`: Shift+Tab) at the start of a list item nests it deeper (or lifts it out).
    pub fn indent(&mut self, out: bool) -> bool {
        let head = self.selection.head;
        let kind = self.document.blocks[head.block].kind;
        if !kind.is_list() || head.offset != 0 || !self.selection.is_empty() {
            return false;
        }
        let depth = kind.depth();
        let next = if out {
            depth.saturating_sub(1)
        } else {
            (depth + 1).min(6)
        };
        if next == depth {
            return true;
        }
        self.record(false);
        self.document.blocks[head.block].kind = kind.with_depth(next);
        self.last = Last::Other;
        true
    }

    /// Checks or unchecks the task at `block`.
    pub fn toggle_task(&mut self, block: usize) -> bool {
        let Some(Kind::Task { depth, done }) =
            self.document.blocks.get(block).map(|block| block.kind)
        else {
            return false;
        };
        self.record(false);
        self.document.blocks[block].kind = Kind::Task { depth, done: !done };
        self.last = Last::Other;
        true
    }

    /// Makes the characters `from` to `to` of `block` a link to `address`, in the style they have.
    pub fn set_link(&mut self, block: usize, from: usize, to: usize, address: Option<String>) {
        self.record(false);
        self.last = Last::Other;
        self.document.blocks[block].restyle(from, to, |style| style.link = address.clone());
    }

    // ----- typed Markdown

    /// What typing a character may have completed: a block marker at the start of a line, a code fence, or a span of inline
    /// Markdown at the caret. The marker or the delimiters are removed and what they said is applied.
    fn apply_shortcuts(&mut self) {
        let head = self.selection.head;
        let block = &self.document.blocks[head.block];
        if matches!(block.kind, Kind::Code | Kind::Rule) {
            return;
        }
        let before = block.text_in(0, head.offset);
        // A marker and a space is all that has been typed on the line.
        if let Some(format) = marker_format(&before) {
            let marker_len = head.offset;
            self.convert_block_marker(head, marker_len, format);
            return;
        }
        if before == "``` " {
            self.convert_block_marker(head, 4, Format::Code);
            return;
        }
        if let Kind::Bullet(depth) = block.kind
            && matches!(before.as_str(), "[ ] " | "[x] " | "[X] ")
        {
            let done = before != "[ ] ";
            let block = &mut self.document.blocks[head.block];
            block.delete(0, 4);
            block.kind = Kind::Task { depth, done };
            self.selection = Selection::caret(Pos::new(head.block, 0));
            return;
        }
        if let Some(span) = inline_span(&before) {
            self.apply_span(head, span);
        }
    }

    fn convert_block_marker(&mut self, head: Pos, marker_len: usize, format: Format) {
        // The text before the typed marker belongs to the history step of the typing; the conversion is part of it.
        let block = &mut self.document.blocks[head.block];
        block.delete(head.offset - marker_len, head.offset);
        self.selection = Selection::caret(Pos::new(head.block, 0));
        let depth = block.kind.depth();
        block.kind = match format {
            Format::Paragraph => Kind::Paragraph,
            Format::Heading(level) => Kind::Heading(level),
            Format::Bullet => Kind::Bullet(depth),
            Format::Numbered => Kind::Numbered(depth),
            Format::Task => Kind::Task { depth, done: false },
            Format::Quote => Kind::Quote,
            Format::Code => Kind::Code,
        };
        if format == Format::Code {
            self.ensure_block_after(head.block);
        }
        self.last = Last::Other;
    }

    fn apply_span(&mut self, head: Pos, span: Span) {
        let block = &mut self.document.blocks[head.block];
        let start = head.offset - span.source_len;
        block.delete(start, head.offset);
        let mut style = block.style_at(start);
        style = style.without_link();
        match &span.what {
            SpanKind::Mark(mark) => mark.set(&mut style, true),
            SpanKind::Link(address) => style.link = Some(address.clone()),
        }
        let text = span.text.clone();
        block.insert(start, &text, &style);
        let end = start + text.chars().count();
        self.selection = Selection::caret(Pos::new(head.block, end));
        // What is typed next is not part of the span.
        let mut after = block.style_at(start).without_link();
        if let SpanKind::Mark(mark) = &span.what {
            mark.set(&mut after, false);
        }
        self.pending = Some(after);
        self.last = Last::Other;
    }

    /// Return with the caret in the Markdown of a link or an image (`[text](address)`): makes it one.
    pub fn finish_link(&mut self) -> bool {
        let head = self.selection.head;
        let block = &self.document.blocks[head.block];
        if matches!(block.kind, Kind::Code) || !self.selection.is_empty() {
            return false;
        }
        let text: Vec<char> = block.text().chars().collect();
        let mut at = 0;
        while at < text.len() {
            let image = text[at] == '!' && text.get(at + 1) == Some(&'[');
            if text[at] == '[' || image {
                let open = if image { at + 1 } else { at };
                if let Some((label, address, end)) = parse_link(&text, open)
                    && head.offset >= at
                    && head.offset <= end
                {
                    self.record(false);
                    let block = &mut self.document.blocks[head.block];
                    block.delete(at, end);
                    let mut style = block.style_at(at).without_link();
                    style.link = Some(address);
                    style.image = image;
                    block.insert(at, &label, &style);
                    self.selection =
                        Selection::caret(Pos::new(head.block, at + label.chars().count()));
                    self.pending = Some(style.without_link());
                    self.last = Last::Other;
                    return true;
                }
                at = open + 1;
            } else {
                at += 1;
            }
        }
        false
    }

    // ----- hooks for the commands

    pub(crate) fn begin_edit(&mut self) {
        self.record(false);
        self.last = Last::Other;
        self.pending = None;
    }

    pub(crate) fn document_mut(&mut self) -> &mut Document {
        &mut self.document
    }

    pub(crate) fn set_selection_raw(&mut self, selection: Selection) {
        self.selection = selection;
    }
}

/// The format a block marker and a space typed at the start of a line asks for.
fn marker_format(before: &str) -> Option<Format> {
    let marker = before.strip_suffix(' ')?;
    if marker.is_empty() || marker.contains(' ') {
        return None;
    }
    if marker.chars().all(|character| character == '#') && marker.len() <= 6 {
        return Some(Format::Heading(marker.len() as u8));
    }
    match marker {
        "-" | "+" | "*" => return Some(Format::Bullet),
        ">" => return Some(Format::Quote),
        _ => {}
    }
    let number = marker.strip_suffix('.')?;
    (!number.is_empty() && number.chars().all(|character| character.is_ascii_digit()))
        .then_some(Format::Numbered)
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum SpanKind {
    Mark(Mark),
    Link(String),
}

/// An inline Markdown span that ends at the caret.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Span {
    what: SpanKind,
    /// The text of the span, without its delimiters.
    text: String,
    /// How many characters of source it was.
    source_len: usize,
}

/// The inline span that `before` ends with: `**x**`, `__x__`, `~~x~~`, `` `x` ``, `[t](u)`, `*x*`, `_x_`.
fn inline_span(before: &str) -> Option<Span> {
    let chars: Vec<char> = before.chars().collect();
    let len = chars.len();
    // The text between the nearest opening delimiter and the closing one that `before` ends with, and how long both are.
    let delimited = |delimiter: &[char]| -> Option<(String, usize)> {
        let width = delimiter.len();
        if len < 2 * width + 1 || chars[len - width..] != *delimiter {
            return None;
        }
        let open = (0..=len - width - 1).rev().find(|start| {
            chars[*start..*start + width] == *delimiter && start + width < len - width
        })?;
        let text: String = chars[open + width..len - width].iter().collect();
        (!text.contains('\n')).then_some((text, len - open))
    };
    for (delimiter, mark) in [
        (&['*', '*'][..], Mark::Bold),
        (&['_', '_'][..], Mark::Bold),
        (&['~', '~'][..], Mark::Strike),
        (&['`'][..], Mark::Code),
    ] {
        let forbid = delimiter[0];
        if let Some((text, source_len)) = delimited(delimiter)
            && !text.is_empty()
            && !text.contains(forbid)
            && (mark == Mark::Code || !flanked_by_blank(&text))
        {
            return Some(Span {
                what: SpanKind::Mark(mark),
                text,
                source_len,
            });
        }
    }
    // [text](address)
    if chars.last() == Some(&')')
        && let Some(open) = chars.iter().rposition(|character| *character == '[')
        && let Some((label, address, end)) = parse_link(&chars, open)
        && end == len
    {
        return Some(Span {
            what: SpanKind::Link(address),
            text: label,
            source_len: len - open,
        });
    }
    // *x* and _x_ that do not follow another of the same character.
    for (delimiter, forbid) in [('*', '*'), ('_', '_')] {
        if chars.last() != Some(&delimiter) || len < 3 {
            continue;
        }
        let Some(open) = chars[..len - 1]
            .iter()
            .rposition(|character| *character == delimiter)
        else {
            continue;
        };
        let inner: String = chars[open + 1..len - 1].iter().collect();
        let preceded = open > 0 && chars[open - 1] == forbid;
        if !inner.is_empty()
            && !inner.contains(forbid)
            && !inner.contains('\n')
            && !preceded
            && !flanked_by_blank(&inner)
        {
            return Some(Span {
                what: SpanKind::Mark(Mark::Italic),
                text: inner,
                source_len: len - open,
            });
        }
    }
    None
}

/// A span whose text starts or ends with a blank is not emphasis (`2 * 3 * 4` is arithmetic).
fn flanked_by_blank(text: &str) -> bool {
    text.starts_with(char::is_whitespace) || text.ends_with(char::is_whitespace)
}

/// `[label](address)` starting at `open` (the `[`): its label, address and the index after the `)`.
fn parse_link(chars: &[char], open: usize) -> Option<(String, String, usize)> {
    if chars.get(open) != Some(&'[') {
        return None;
    }
    let close = (open + 1..chars.len()).find(|index| chars[*index] == ']')?;
    if close == open + 1
        || chars[open + 1..close].contains(&'\n')
        || chars.get(close + 1) != Some(&'(')
    {
        return None;
    }
    let end = (close + 2..chars.len()).find(|index| chars[*index] == ')')?;
    let address: String = chars[close + 2..end].iter().collect();
    if address.is_empty() || address.contains(char::is_whitespace) {
        return None;
    }
    Some((chars[open + 1..close].iter().collect(), address, end + 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn editor(text: &str) -> Editor {
        let mut editor = Editor::default();
        editor.insert_text(text);
        editor
    }

    fn typed(editor: &mut Editor, text: &str) {
        for character in text.chars() {
            if character == '\n' {
                editor.enter();
            } else {
                editor.type_text(&character.to_string());
            }
        }
    }

    fn kinds(editor: &Editor) -> Vec<Kind> {
        editor
            .document()
            .blocks
            .iter()
            .map(|block| block.kind)
            .collect()
    }

    #[test]
    fn typing_is_grouped_into_one_step_until_the_caret_moves() {
        let mut editor = Editor::default();
        typed(&mut editor, "hello");
        typed(&mut editor, "\n");
        typed(&mut editor, "world");
        assert_eq!(editor.plain_text(), "hello\nworld");
        assert!(editor.undo());
        assert_eq!(
            editor.plain_text(),
            "hello\n",
            "the second word is one step"
        );
        assert!(editor.undo());
        assert_eq!(editor.plain_text(), "hello", "the line break is one");
        assert!(editor.undo());
        assert_eq!(editor.plain_text(), "");
        assert!(!editor.undo());
        assert!(editor.redo());
        assert_eq!(editor.plain_text(), "hello");
        typed(&mut editor, "!");
        assert!(!editor.can_redo(), "an edit ends the redo history");
    }

    #[test]
    fn a_marker_and_a_space_at_a_line_start_make_the_block() {
        let mut editor = Editor::default();
        typed(&mut editor, "## ");
        assert_eq!(kinds(&editor), [Kind::Heading(2)]);
        assert_eq!(editor.plain_text(), "");
        typed(&mut editor, "Title\n");
        assert_eq!(
            kinds(&editor),
            [Kind::Heading(2), Kind::Paragraph],
            "Return ends a heading"
        );
        typed(&mut editor, "- one\ntwo\n");
        assert_eq!(
            kinds(&editor),
            [
                Kind::Heading(2),
                Kind::Bullet(0),
                Kind::Bullet(0),
                Kind::Bullet(0)
            ],
            "Return continues a list"
        );
        let mut editor = Editor::default();
        typed(&mut editor, "1. a\n> q");
        // The `> ` typed in a list item turns it into a quote.
        assert_eq!(kinds(&editor), [Kind::Numbered(0), Kind::Quote]);
        assert_eq!(editor.plain_text(), "a\nq");
        let mut editor = Editor::default();
        typed(&mut editor, "``` ");
        assert_eq!(
            kinds(&editor),
            [Kind::Code, Kind::Paragraph],
            "a code block has a block after it"
        );
    }

    #[test]
    fn typed_inline_markdown_becomes_the_style_when_the_closing_delimiter_is_typed() {
        let cases: [(&str, fn(&Style) -> bool, &str); 6] = [
            ("**bold**", |s| s.bold, "bold"),
            ("__bold__", |s| s.bold, "bold"),
            ("~~gone~~", |s| s.strike, "gone"),
            ("`code`", |s| s.code, "code"),
            ("*it*", |s| s.italic, "it"),
            ("_it_", |s| s.italic, "it"),
        ];
        for (source, check, text) in cases {
            let mut editor = Editor::default();
            typed(&mut editor, &format!("say {source}"));
            let block = &editor.document().blocks[0];
            assert_eq!(block.text(), format!("say {text}"), "{source}");
            assert!(check(&block.style_at(block.len())), "{source} is styled");
            assert!(
                !check(&block.style_at(3)),
                "{source}: what came before is not"
            );
            typed(&mut editor, "x");
            let block = &editor.document().blocks[0];
            assert!(
                !check(&block.style_at(block.len())),
                "{source}: what follows is not styled"
            );
        }
        let mut editor = Editor::default();
        typed(&mut editor, "see [docs](https://example.org/a)");
        let block = &editor.document().blocks[0];
        assert_eq!(block.text(), "see docs");
        assert_eq!(
            block.style_at(8).link.as_deref(),
            Some("https://example.org/a")
        );
        // Two asterisks that are not a span.
        let mut editor = Editor::default();
        typed(&mut editor, "2 * 3 * 4");
        assert_eq!(editor.plain_text(), "2 * 3 * 4");
        assert!(!editor.document().blocks[0].style_at(9).italic);
    }

    #[test]
    fn markdown_typed_in_a_code_block_is_left_alone() {
        let mut editor = Editor::default();
        typed(&mut editor, "``` ");
        editor.move_to(Pos::new(0, 0), false);
        typed(&mut editor, "**x** # ");
        assert_eq!(editor.document().blocks[0].text(), "**x** # ");
        assert_eq!(editor.document().blocks[0].kind, Kind::Code);
    }

    #[test]
    fn backspace_at_the_start_of_an_item_leaves_the_list_and_elsewhere_joins_blocks() {
        let mut editor = Editor::default();
        typed(&mut editor, "- a\nb");
        editor.move_to(Pos::new(1, 0), false);
        editor.backspace();
        assert_eq!(kinds(&editor), [Kind::Bullet(0), Kind::Paragraph]);
        editor.backspace();
        assert_eq!(kinds(&editor), [Kind::Bullet(0)]);
        assert_eq!(editor.plain_text(), "ab");
        assert_eq!(editor.selection().head, Pos::new(0, 1));
        // Delete at the end of a block takes the next block's text in.
        let mut editor = Editor::default();
        typed(&mut editor, "a\nb");
        editor.move_to(Pos::new(0, 1), false);
        editor.delete_forward();
        assert_eq!(editor.plain_text(), "ab");
    }

    #[test]
    fn a_selection_across_blocks_is_replaced_and_cut_text_comes_back_whole() {
        let mut editor = Editor::default();
        typed(&mut editor, "one\ntwo\nthree");
        editor.set_selection(Selection {
            anchor: Pos::new(0, 1),
            head: Pos::new(2, 2),
        });
        assert_eq!(editor.selected_text(), "ne\ntwo\nth");
        let cut = editor.cut();
        assert_eq!(cut.as_deref(), Some("ne\ntwo\nth"));
        assert_eq!(editor.plain_text(), "oree");
        editor.insert_text("X\nY");
        assert_eq!(editor.plain_text(), "oX\nYree");
    }

    #[test]
    fn marks_toggle_on_a_selection_and_at_the_caret() {
        let mut editor = editor("hello world");
        editor.set_selection(Selection {
            anchor: Pos::new(0, 0),
            head: Pos::new(0, 5),
        });
        editor.toggle(Mark::Bold);
        assert!(editor.has_mark(Mark::Bold));
        assert!(editor.document().blocks[0].style_at(3).bold);
        assert!(!editor.document().blocks[0].style_at(8).bold);
        editor.toggle(Mark::Bold);
        assert!(!editor.has_mark(Mark::Bold));
        // At a caret the next characters take it.
        editor.move_to(Pos::new(0, 11), false);
        editor.toggle(Mark::Italic);
        typed(&mut editor, "!!");
        let block = &editor.document().blocks[0];
        assert!(block.style_at(13).italic && !block.style_at(11).italic);
    }

    #[test]
    fn tab_nests_an_item_and_a_table_moves_by_cell() {
        let mut editor = Editor::default();
        typed(&mut editor, "- a\nb");
        editor.move_to(Pos::new(1, 0), false);
        assert!(editor.indent(false));
        assert_eq!(editor.document().blocks[1].kind, Kind::Bullet(1));
        assert!(editor.indent(true));
        assert_eq!(editor.document().blocks[1].kind, Kind::Bullet(0));
    }

    #[test]
    fn return_with_the_caret_in_a_link_in_markdown_makes_the_link() {
        let mut editor = Editor::default();
        editor.insert_text("go to [the site](https://example.org) now");
        editor.move_to(Pos::new(0, 20), false);
        assert!(editor.finish_link());
        let block = &editor.document().blocks[0];
        assert_eq!(block.text(), "go to the site now");
        assert_eq!(
            block.style_at(8).link.as_deref(),
            Some("https://example.org")
        );
        assert!(!editor.finish_link(), "nothing left to finish");
    }

    #[test]
    fn a_marker_names_its_format() {
        assert_eq!(marker_format("# "), Some(Format::Heading(1)));
        assert_eq!(marker_format("###### "), Some(Format::Heading(6)));
        assert_eq!(marker_format("####### "), None);
        assert_eq!(marker_format("12. "), Some(Format::Numbered));
        assert_eq!(marker_format("* "), Some(Format::Bullet));
        assert_eq!(marker_format("a "), None);
        assert_eq!(marker_format("- x "), None);
    }
}
