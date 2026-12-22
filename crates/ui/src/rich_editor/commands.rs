//! The commands of the slash menu and the rows of the context menu, and what each does to the document.
//!
//! The slash menu opens while the text before the caret ends in `/` and a query, at a line start or after a blank. Choosing a
//! command removes that text and applies the command at the place it was: a block command starts a block (after a break when
//! there was text before it), an inline one inserts a span and selects what a person will want to replace, a link inserts
//! Markdown for the person to finish.

use super::edit::{Editor, Format};
use super::model::{Block, Kind, Mark, Pos, Selection, Style};

/// What stands in the slot at the left of a command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Glyph {
    /// A symbolic icon, by its name.
    Icon(&'static str),
    /// Two or three characters set in the interface face.
    Label(&'static str),
}

/// One entry of the slash menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SlashCommand {
    pub id: &'static str,
    pub title: &'static str,
    pub hint: &'static str,
    /// Words the search matches besides the title.
    pub aliases: &'static str,
    pub glyph: Glyph,
}

const fn command(
    id: &'static str,
    title: &'static str,
    hint: &'static str,
    aliases: &'static str,
    glyph: Glyph,
) -> SlashCommand {
    SlashCommand {
        id,
        title,
        hint,
        aliases,
        glyph,
    }
}

/// Every command, in the order an empty query lists them.
pub const COMMANDS: &[SlashCommand] = &[
    command(
        "plain",
        "Text",
        "Start a plain paragraph",
        "text plain paragraph",
        Glyph::Icon("format-text-plaintext-symbolic"),
    ),
    command(
        "heading1",
        "Heading 1",
        "Large heading",
        "h1 # heading",
        Glyph::Label("H1"),
    ),
    command(
        "heading2",
        "Heading 2",
        "Medium heading",
        "h2 ## heading",
        Glyph::Label("H2"),
    ),
    command(
        "heading3",
        "Heading 3",
        "Small heading",
        "h3 ### heading",
        Glyph::Label("H3"),
    ),
    command(
        "bullet",
        "Bulleted list",
        "A list with bullet points",
        "bullet list unordered",
        Glyph::Icon("view-list-symbolic"),
    ),
    command(
        "numbered",
        "Numbered list",
        "A list with numbered steps",
        "num numbered list ordered",
        Glyph::Icon("view-list-ordered-symbolic"),
    ),
    command(
        "todo",
        "To-do list",
        "A checklist for tasks",
        "todo to-do checkbox task checklist",
        Glyph::Icon("checkbox-checked-symbolic"),
    ),
    command(
        "table",
        "Table",
        "Two columns with editable cells",
        "table columns rows grid",
        Glyph::Icon("table-symbolic"),
    ),
    command(
        "quote",
        "Quote",
        "Set a quotation apart",
        "quote blockquote",
        Glyph::Icon("format-quote-symbolic"),
    ),
    command(
        "divider",
        "Divider",
        "Separate sections with a line",
        "div divider separator horizontal rule",
        Glyph::Icon("list-remove-symbolic"),
    ),
    command(
        "code",
        "Code block",
        "Keep code and spacing literal",
        "code fenced preformatted",
        Glyph::Icon("format-code-symbolic"),
    ),
    command(
        "bold",
        "Bold",
        "Write bold text",
        "bold strong",
        Glyph::Icon("format-text-bold-symbolic"),
    ),
    command(
        "italic",
        "Italic",
        "Write italic text",
        "italic italics emphasis",
        Glyph::Icon("format-text-italic-symbolic"),
    ),
    command(
        "strikeout",
        "Strikethrough",
        "Cross out text",
        "strike strikethrough strikeout",
        Glyph::Icon("format-text-strikethrough-symbolic"),
    ),
    command(
        "inlineCode",
        "Inline code",
        "Code within a sentence",
        "inline code monospace",
        Glyph::Icon("format-code-symbolic"),
    ),
    command(
        "link",
        "Link",
        "Insert and edit a Markdown link",
        "link url web bookmark book",
        Glyph::Icon("insert-link-symbolic"),
    ),
    command(
        "image",
        "Image",
        "Insert a Markdown image URL or file path",
        "image picture photo",
        Glyph::Icon("image-generic-symbolic"),
    ),
    command(
        "date",
        "Date",
        "Insert today's date",
        "date today timestamp",
        Glyph::Icon("x-office-calendar-symbolic"),
    ),
    command(
        "duplicate",
        "Duplicate block",
        "Copy the current paragraph below it",
        "duplicate copy block",
        Glyph::Icon("edit-copy-symbolic"),
    ),
    command(
        "delete",
        "Delete block",
        "Remove the current paragraph",
        "delete remove block",
        Glyph::Icon("edit-delete-symbolic"),
    ),
    command(
        "heading4",
        "Heading 4",
        "Fourth-level heading",
        "h4 #### heading",
        Glyph::Label("H4"),
    ),
    command(
        "heading5",
        "Heading 5",
        "Fifth-level heading",
        "h5 ##### heading",
        Glyph::Label("H5"),
    ),
    command(
        "heading6",
        "Heading 6",
        "Sixth-level heading",
        "h6 ###### heading",
        Glyph::Label("H6"),
    ),
];

/// The commands whose title and aliases contain every word of `query`, those that have the whole query as an alias first.
pub fn search(query: &str) -> Vec<&'static SlashCommand> {
    let query = query.to_lowercase();
    let query = query.trim();
    let terms: Vec<&str> = query.split_whitespace().collect();
    let found: Vec<&SlashCommand> = COMMANDS
        .iter()
        .filter(|command| {
            let words = format!("{} {}", command.title, command.aliases).to_lowercase();
            terms.iter().all(|term| words.contains(term))
        })
        .collect();
    let exact = |command: &&SlashCommand| command.aliases.split(' ').any(|alias| alias == query);
    found
        .iter()
        .copied()
        .filter(exact)
        .chain(found.iter().copied().filter(|command| !exact(command)))
        .collect()
}

/// The slash token at the end of `before` (the text of a block up to the caret): where it starts, in characters, and the
/// query after the slash. A slash opens it at the start or after a blank, and the query is up to 48 letters, digits, spaces,
/// `#`, `_` and `-`.
pub fn token(before: &str) -> Option<(usize, String)> {
    let chars: Vec<char> = before.chars().collect();
    for (at, character) in chars.iter().enumerate() {
        if *character != '/' || (at > 0 && !chars[at - 1].is_whitespace()) {
            continue;
        }
        let query = &chars[at + 1..];
        if query.len() <= 48
            && query.iter().all(|character| {
                character.is_ascii_alphanumeric() || matches!(character, ' ' | '#' | '_' | '-')
            })
        {
            return Some((at, query.iter().collect()));
        }
    }
    None
}

/// A row of the context menu: what it does, the words on it and the key beside it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuAction {
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    SelectAll,
    Toggle(Mark),
    Format(Format),
    /// Opens the list of heading levels in place of the menu.
    Headings,
    /// Goes back from the list of levels.
    Back,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MenuRow {
    pub action: MenuAction,
    pub title: &'static str,
    /// The shortcut, or the chevron of a row that opens a list.
    pub key: &'static str,
    /// A rule above the row.
    pub divider: bool,
}

const fn row(action: MenuAction, title: &'static str, key: &'static str, divider: bool) -> MenuRow {
    MenuRow {
        action,
        title,
        key,
        divider,
    }
}

/// The context menu: fifteen rows in four groups.
pub const MENU_ROWS: &[MenuRow] = &[
    row(MenuAction::Undo, "Undo", "Ctrl+Z", false),
    row(MenuAction::Redo, "Redo", "Ctrl+Shift+Z", false),
    row(MenuAction::Cut, "Cut", "Ctrl+X", true),
    row(MenuAction::Copy, "Copy", "Ctrl+C", false),
    row(MenuAction::Paste, "Paste", "Ctrl+V", false),
    row(MenuAction::SelectAll, "Select all", "Ctrl+A", false),
    row(MenuAction::Toggle(Mark::Bold), "Bold", "Ctrl+B", true),
    row(MenuAction::Toggle(Mark::Italic), "Italic", "Ctrl+I", false),
    row(MenuAction::Toggle(Mark::Strike), "Strikethrough", "", false),
    row(MenuAction::Headings, "Heading", "›", true),
    row(
        MenuAction::Format(Format::Bullet),
        "Bulleted list",
        "",
        false,
    ),
    row(
        MenuAction::Format(Format::Numbered),
        "Numbered list",
        "",
        false,
    ),
    row(MenuAction::Format(Format::Quote), "Quote", "", false),
    row(MenuAction::Format(Format::Code), "Code block", "", false),
    row(
        MenuAction::Format(Format::Paragraph),
        "Plain text",
        "",
        false,
    ),
];

/// The list of heading levels: a Back row, then levels 1 to 6.
pub const HEADING_ROWS: &[MenuRow] = &[
    row(MenuAction::Back, "Back", "‹", false),
    row(
        MenuAction::Format(Format::Heading(1)),
        "Heading 1",
        "",
        true,
    ),
    row(
        MenuAction::Format(Format::Heading(2)),
        "Heading 2",
        "",
        false,
    ),
    row(
        MenuAction::Format(Format::Heading(3)),
        "Heading 3",
        "",
        false,
    ),
    row(
        MenuAction::Format(Format::Heading(4)),
        "Heading 4",
        "",
        false,
    ),
    row(
        MenuAction::Format(Format::Heading(5)),
        "Heading 5",
        "",
        false,
    ),
    row(
        MenuAction::Format(Format::Heading(6)),
        "Heading 6",
        "",
        false,
    ),
];

impl Editor {
    /// Applies a context menu row that edits the document (the clipboard ones are the view's). `Format::Heading(2)` is the
    /// heading of the menu's "Heading" row.
    pub fn apply_action(&mut self, action: MenuAction) -> bool {
        match action {
            MenuAction::Undo => self.undo(),
            MenuAction::Redo => self.redo(),
            MenuAction::SelectAll => {
                self.select_all();
                true
            }
            MenuAction::Toggle(mark) => self.toggle(mark),
            MenuAction::Format(format) => self.format_blocks(format),
            MenuAction::Cut
            | MenuAction::Copy
            | MenuAction::Paste
            | MenuAction::Headings
            | MenuAction::Back => false,
        }
    }

    /// Runs the slash command `id` in place of the text that starts at `token_start` in the caret's block and ends at the
    /// caret. `today` is the date to insert, as `yyyy-MM-dd`. One step of the history.
    pub fn run_command(&mut self, id: &str, token_start: usize, today: &str) -> bool {
        self.begin_edit();
        let head = self.selection().head;
        let start = token_start.min(head.offset);
        self.document_mut().blocks[head.block].delete(start, head.offset);
        self.set_selection_raw(Selection::caret(Pos::new(head.block, start)));
        let at = Pos::new(head.block, start);
        match id {
            "plain" => self.start_block(at, Kind::Paragraph, false),
            "heading1" | "heading2" | "heading3" | "heading4" | "heading5" | "heading6" => {
                let level = id.as_bytes()[7] - b'0';
                self.start_block(at, Kind::Heading(level), false);
            }
            "bullet" => self.start_block(at, Kind::Bullet(0), false),
            "numbered" => self.start_block(at, Kind::Numbered(0), false),
            "todo" => self.start_block(
                at,
                Kind::Task {
                    depth: 0,
                    done: false,
                },
                false,
            ),
            "quote" => self.start_block(at, Kind::Quote, false),
            "code" => self.start_block(at, Kind::Code, true),
            "divider" => self.insert_rule(at),
            "table" => self.insert_table(at),
            "bold" => self.insert_span(at, "Bold text", Mark::Bold),
            "italic" => self.insert_span(at, "Italic text", Mark::Italic),
            "strikeout" => self.insert_span(at, "Text", Mark::Strike),
            "inlineCode" => self.insert_span(at, "code", Mark::Code),
            "link" => self.insert_literal(
                at,
                "[Link text](https://example.com)",
                "https://example.com",
            ),
            "image" => self.insert_literal(
                at,
                "![Image description](file:///path/to/image.png)",
                "file:///path/to/image.png",
            ),
            "date" => self.insert_literal(at, today, ""),
            "duplicate" => self.duplicate_block(at),
            "delete" => self.delete_block(at),
            _ => return false,
        }
        true
    }

    /// Makes the text from `at` on a block of `kind`: the block it is in when nothing comes before it, a new one after a
    /// break otherwise. Returns the index of the block.
    fn start_block(&mut self, at: Pos, kind: Kind, room_after: bool) {
        let index = self.break_before(at);
        let blocks = &mut self.document_mut().blocks;
        if !matches!(blocks[index].kind, Kind::Cell { .. }) {
            blocks[index].kind = kind;
        }
        self.set_selection_raw(Selection::caret(Pos::new(index, 0)));
        if room_after && index + 1 >= self.document().blocks.len() {
            self.document_mut().blocks.push(Block::new(Kind::Paragraph));
        }
    }

    /// Splits the block at `at` when something comes before it; returns the index of the block that starts there.
    fn break_before(&mut self, at: Pos) -> usize {
        let blocks = &mut self.document_mut().blocks;
        if at.offset == 0 || blocks[at.block].text_in(0, at.offset).trim().is_empty() {
            return at.block;
        }
        let tail = blocks[at.block].split_off(at.offset);
        let mut next = Block::new(Kind::Paragraph);
        next.runs = tail;
        blocks.insert(at.block + 1, next);
        at.block + 1
    }

    fn insert_rule(&mut self, at: Pos) {
        let index = self.break_before(at);
        let blocks = &mut self.document_mut().blocks;
        if blocks[index].is_empty() && blocks[index].kind == Kind::Paragraph {
            blocks[index].kind = Kind::Rule;
            blocks.insert(index + 1, Block::new(Kind::Paragraph));
        } else {
            blocks.insert(index, Block::new(Kind::Rule));
            // What came after the command stays in its own block below the rule.
        }
        let below = index + 1;
        self.set_selection_raw(Selection::caret(Pos::new(below, 0)));
    }

    fn insert_table(&mut self, at: Pos) {
        let index = self.break_before(at);
        let table = self
            .document()
            .blocks
            .iter()
            .filter_map(|block| match block.kind {
                Kind::Cell { table, .. } => Some(table),
                _ => None,
            })
            .max()
            .map_or(1, |most| most + 1);
        let cell = |column: u8, text: &str| Block::plain(Kind::Cell { table, column }, text);
        let mut cells = vec![cell(0, "Column 1"), cell(1, "Column 2")];
        for _ in 0..2 {
            cells.extend([cell(0, ""), cell(1, "")]);
        }
        let blocks = &mut self.document_mut().blocks;
        let replaces = blocks[index].is_empty() && blocks[index].kind == Kind::Paragraph;
        let count = cells.len();
        if replaces {
            blocks.splice(index..=index, cells);
            blocks.insert(index + count, Block::new(Kind::Paragraph));
        } else {
            blocks.splice(index..index, cells);
        }
        self.set_selection_raw(Selection {
            anchor: Pos::new(index, 0),
            head: Pos::new(index, "Column 1".len()),
        });
    }

    fn insert_span(&mut self, at: Pos, text: &str, mark: Mark) {
        let mut style = self.typing_style().without_link();
        style.bold = false;
        style.italic = false;
        style.strike = false;
        style.code = false;
        mark.set(&mut style, true);
        self.document_mut().blocks[at.block].insert(at.offset, text, &style);
        let end = at.offset + text.chars().count();
        self.set_selection_raw(Selection {
            anchor: at,
            head: Pos::new(at.block, end),
        });
    }

    /// Inserts `text` as written, in the style at the caret, and selects `select` inside it (the caret after it when empty).
    fn insert_literal(&mut self, at: Pos, text: &str, select: &str) {
        let style: Style = self.typing_style().without_link();
        self.document_mut().blocks[at.block].insert(at.offset, text, &style);
        let end = at.offset + text.chars().count();
        let selection = text
            .find(select)
            .filter(|_| !select.is_empty())
            .map(|byte| {
                let from = at.offset + text[..byte].chars().count();
                Selection {
                    anchor: Pos::new(at.block, from),
                    head: Pos::new(at.block, from + select.chars().count()),
                }
            })
            .unwrap_or_else(|| Selection::caret(Pos::new(at.block, end)));
        self.set_selection_raw(selection);
    }

    fn duplicate_block(&mut self, at: Pos) {
        let blocks = &mut self.document_mut().blocks;
        if matches!(blocks[at.block].kind, Kind::Cell { .. }) {
            return;
        }
        let copy = blocks[at.block].clone();
        let len = copy.len();
        blocks.insert(at.block + 1, copy);
        self.set_selection_raw(Selection::caret(Pos::new(at.block + 1, len)));
    }

    fn delete_block(&mut self, at: Pos) {
        let blocks = &mut self.document_mut().blocks;
        let block = &mut blocks[at.block];
        block.runs.clear();
        if !matches!(block.kind, Kind::Cell { .. }) {
            block.kind = Kind::Paragraph;
        }
        self.set_selection_raw(Selection::caret(Pos::new(at.block, 0)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn editor_with(text: &str) -> Editor {
        let mut editor = Editor::default();
        editor.insert_text(text);
        editor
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
    fn the_token_is_a_slash_at_a_line_start_or_after_a_blank_with_a_short_query() {
        assert_eq!(token("/"), Some((0, String::new())));
        assert_eq!(token("note /he"), Some((5, "he".to_owned())));
        assert_eq!(token("a/b"), None, "a slash inside a word is not one");
        assert_eq!(token("/heading 2"), Some((0, "heading 2".to_owned())));
        assert_eq!(
            token("/ab.c"),
            None,
            "a character the query cannot hold ends it"
        );
        assert_eq!(token(&format!("/{}", "a".repeat(49))), None);
        assert_eq!(token("path /usr/bin"), None);
    }

    #[test]
    fn search_matches_every_word_in_the_title_or_aliases_and_puts_exact_aliases_first() {
        let titles = |query: &str| -> Vec<&str> {
            search(query).iter().map(|command| command.title).collect()
        };
        assert_eq!(titles("").len(), COMMANDS.len());
        assert_eq!(titles("h1"), ["Heading 1"]);
        assert_eq!(titles("zzz"), Vec::<&str>::new());
        // `heading` is an alias of Heading 1 to 6 and a word of their titles: table order.
        assert_eq!(
            &titles("heading")[..3],
            ["Heading 1", "Heading 2", "Heading 3"]
        );
        // "list" is an alias of three commands; the whole query as an alias comes before a partial match.
        assert_eq!(titles("todo")[0], "To-do list");
        assert_eq!(titles("bullet list")[0], "Bulleted list");
    }

    #[test]
    fn a_block_command_after_text_starts_a_new_block_and_one_at_a_line_start_changes_the_block() {
        let mut editor = editor_with("note /h2");
        assert!(editor.run_command("heading2", 5, ""));
        assert_eq!(editor.plain_text(), "note \n");
        assert_eq!(kinds(&editor), [Kind::Paragraph, Kind::Heading(2)]);
        let mut editor = editor_with("/todo");
        editor.run_command("todo", 0, "");
        assert_eq!(
            kinds(&editor),
            [Kind::Task {
                depth: 0,
                done: false
            }]
        );
        assert!(editor.undo());
        assert_eq!(
            editor.plain_text(),
            "/todo",
            "one step undoes the command and brings the text back"
        );
    }

    #[test]
    fn code_and_divider_and_table_leave_a_block_to_type_in_below() {
        let mut editor = editor_with("/code");
        editor.run_command("code", 0, "");
        assert_eq!(kinds(&editor), [Kind::Code, Kind::Paragraph]);
        let mut editor = editor_with("/div");
        editor.run_command("divider", 0, "");
        assert_eq!(kinds(&editor), [Kind::Rule, Kind::Paragraph]);
        assert_eq!(editor.selection().head, Pos::new(1, 0));
        let mut editor = editor_with("/table");
        editor.run_command("table", 0, "");
        let cells = editor
            .document()
            .blocks
            .iter()
            .filter(|block| matches!(block.kind, Kind::Cell { .. }))
            .count();
        assert_eq!(cells, 6, "a header row and two rows of two columns");
        assert_eq!(
            editor.document().blocks.last().map(|block| block.kind),
            Some(Kind::Paragraph)
        );
        // `Column 1` is selected, so typing names the column.
        assert_eq!(editor.selected_text(), "Column 1");
    }

    #[test]
    fn inline_commands_insert_a_selected_span_and_a_link_inserts_markdown_to_finish() {
        let mut editor = editor_with("a /bo");
        editor.run_command("bold", 2, "");
        assert_eq!(editor.document().blocks[0].text(), "a Bold text");
        assert_eq!(editor.selected_text(), "Bold text");
        assert!(editor.document().blocks[0].style_at(5).bold);
        let mut editor = editor_with("/link");
        editor.run_command("link", 0, "");
        assert_eq!(editor.plain_text(), "[Link text](https://example.com)");
        assert_eq!(editor.selected_text(), "https://example.com");
        let mut editor = editor_with("/date");
        editor.run_command("date", 0, "2026-12-22");
        assert_eq!(editor.plain_text(), "2026-12-22");
    }

    #[test]
    fn duplicate_and_delete_act_on_the_whole_block() {
        let mut editor = editor_with("keep me");
        editor.insert_text("/dup");
        editor.run_command("duplicate", 7, "");
        assert_eq!(editor.plain_text(), "keep me\nkeep me");
        editor.run_command("delete", 0, "");
        assert_eq!(editor.plain_text(), "keep me\n");
    }

    #[test]
    fn the_context_menu_has_fifteen_rows_in_four_groups_and_six_heading_levels() {
        assert_eq!(MENU_ROWS.len(), 15);
        assert_eq!(MENU_ROWS.iter().filter(|row| row.divider).count(), 3);
        assert_eq!(HEADING_ROWS.len(), 7);
        let mut editor = editor_with("a\nb");
        editor.select_all();
        assert!(editor.apply_action(MenuAction::Format(Format::Numbered)));
        assert_eq!(kinds(&editor), [Kind::Numbered(0), Kind::Numbered(0)]);
        assert!(editor.apply_action(MenuAction::Format(Format::Code)));
        assert_eq!(editor.document().blocks[0].text(), "a\nb");
    }
}
