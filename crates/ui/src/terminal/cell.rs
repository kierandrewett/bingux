//! One row of the grid read out as plain cells, for the painter and for the word under a pointer.
//!
//! The grid keeps a style table and a table of extras (combining marks, links) beside the squares; a cell here has
//! them resolved. The layout of the read follows `rio-vt`'s `Square`: a wide character is a `Wide` cell followed by a
//! spacer, and a cell that only has a background colour carries it in the square itself.

use rio_vt::config::colors::{AnsiColor, ColorRgb};
use rio_vt::crosswords::Crosswords;
use rio_vt::crosswords::grid::ExtrasTable;
use rio_vt::crosswords::pos::{Column, Line};
use rio_vt::crosswords::square::{ContentTag, Square, Wide};
use rio_vt::crosswords::style::{Style, StyleFlags};
use rio_vt::event::EventListener;

/// A cell with its colours and attributes resolved.
#[derive(Clone, Debug)]
pub(crate) struct Cell {
    pub(crate) character: char,
    pub(crate) foreground: AnsiColor,
    pub(crate) background: AnsiColor,
    pub(crate) flags: StyleFlags,
    /// The cell is the left half of a double-width character.
    pub(crate) wide: bool,
    /// The cell is the right half of a double-width character: nothing is drawn in it.
    pub(crate) spacer: bool,
    /// Combining marks drawn with the character.
    pub(crate) marks: Vec<char>,
}

impl Cell {
    fn from_square(square: &Square, styles: &[Style], extras: &ExtrasTable) -> Self {
        let (style, extra) = match square.content_tag() {
            ContentTag::Codepoint => (
                styles
                    .get(square.style_id() as usize)
                    .copied()
                    .unwrap_or_default(),
                square.extras_id().and_then(|id| extras.get(id)),
            ),
            ContentTag::BgPalette => (
                Style {
                    bg: AnsiColor::Indexed(square.bg_palette_index()),
                    ..Style::default()
                },
                None,
            ),
            ContentTag::BgRgb => {
                let (r, g, b) = square.bg_rgb();
                (
                    Style {
                        bg: AnsiColor::Spec(ColorRgb { r, g, b }),
                        ..Style::default()
                    },
                    None,
                )
            }
        };
        Cell {
            character: square.c(),
            foreground: style.fg,
            background: style.bg,
            flags: style.flags,
            wide: matches!(square.wide(), Wide::Wide),
            spacer: matches!(square.wide(), Wide::Spacer | Wide::LeadingSpacer),
            marks: extra
                .map(|extra| extra.zerowidth.clone())
                .unwrap_or_default(),
        }
    }

    /// The character the cell shows: empty cells and tabs are spaces.
    pub(crate) fn shown(&self) -> char {
        match self.character {
            '\0' | '\t' => ' ',
            character => character,
        }
    }
}

/// The viewport row `row` (0 is the top of what is shown, scrolled back or not) read into `cells`.
pub(crate) fn read_row<T: EventListener>(term: &Crosswords<T>, row: usize, cells: &mut Vec<Cell>) {
    let line = &term.grid[Line(row as i32 - term.display_offset() as i32)];
    let styles = term.grid.styles();
    let extras = &term.grid.extras_table;
    cells.clear();
    cells.extend(
        (0..term.columns()).map(|column| Cell::from_square(&line[Column(column)], styles, extras)),
    );
}

/// The characters that make up a word in a double click, besides letters and digits: `:@-./_~`, so a path, an address or an
/// option is one word, as the terminal widget has them.
const WORD_CHARACTERS: &str = ":@-./_~";

fn is_word(cell: &Cell) -> bool {
    let character = cell.shown();
    character.is_alphanumeric() || WORD_CHARACTERS.contains(character)
}

/// The columns `[first, last]` of the word at `column`, or of the run of blanks it is in. A wide character is its two
/// cells.
pub(crate) fn word_span(cells: &[Cell], column: usize) -> (usize, usize) {
    let column = column.min(cells.len().saturating_sub(1));
    // A spacer belongs to the cell before it.
    let column = if cells.get(column).is_some_and(|cell| cell.spacer) {
        column.saturating_sub(1)
    } else {
        column
    };
    let Some(here) = cells.get(column) else {
        return (0, 0);
    };
    let class = if is_word(here) {
        1
    } else if here.shown() == ' ' {
        2
    } else {
        3
    };
    let same = |cell: &Cell| {
        let other = if is_word(cell) {
            1
        } else if cell.shown() == ' ' {
            2
        } else {
            3
        };
        cell.spacer || other == class
    };
    let mut first = column;
    while first > 0 && same(&cells[first - 1]) {
        first -= 1;
    }
    let mut last = column;
    while last + 1 < cells.len() && same(&cells[last + 1]) {
        last += 1;
    }
    (first, last)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rio_vt::config::colors::NamedColor;

    fn cells(text: &str) -> Vec<Cell> {
        text.chars()
            .map(|character| Cell {
                character,
                foreground: AnsiColor::Named(NamedColor::Foreground),
                background: AnsiColor::Named(NamedColor::Background),
                flags: StyleFlags::empty(),
                wide: false,
                spacer: false,
                marks: Vec::new(),
            })
            .collect()
    }

    #[test]
    fn a_word_runs_over_path_characters_and_stops_at_blanks_and_brackets() {
        let row = cells("cd ~/dev/bingux-ui (now)");
        assert_eq!(word_span(&row, 4), (3, 17));
        assert_eq!(word_span(&row, 0), (0, 1));
        // The run of blanks is a selection of its own.
        assert_eq!(word_span(&row, 2), (2, 2));
        assert_eq!(word_span(&row, 18), (18, 18));
        // A bracket is a word of its own, and the word inside it is another.
        assert_eq!(word_span(&row, 19), (19, 19));
        assert_eq!(word_span(&row, 21), (20, 22));
    }
}
