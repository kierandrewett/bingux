//! Drawing the grid: cell backgrounds, the selection tint, glyph runs, the lines under and through text, the cursor.
//!
//! The painter runs inside a box's fill callback, on a canvas in logical pixels with its origin at the box's corner. The
//! grid is read once when the element renders, into a [`Screen`], and every paint of that render draws from it (see there). A glyph is placed at its cell's x, so a column stays a column
//! whatever the font's advance; a character the font has no glyph for, and a double-width one, is laid out by the text
//! engine (which falls back through the system's fonts) in the cell it belongs to.

use freya::engine::prelude::{
    Canvas, Font, FontCollection, FontEdging, FontHinting, FontStyle, Paint as Pen, PaintStyle,
    ParagraphBuilder, ParagraphStyle, SkRect, TextBlob, TextStyle as SkTextStyle,
};
use freya::prelude::{Color, FillRenderContext};
use rio_vt::ansi::CursorShape;
use rio_vt::crosswords::style::StyleFlags;

use super::cell::{Cell, read_row};
use super::palette::{Ground, TerminalPalette};
use super::session::TerminalSession;
use rio_vt::selection::SelectionRange;
use std::rc::Rc;

/// The room round the grid: one pixel on each side.
pub(crate) const MARGIN: f32 = 1.0;

/// The size of a cell and where the baseline sits in it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Geometry {
    pub(crate) width: f32,
    pub(crate) height: f32,
    pub(crate) ascent: f32,
}

impl Geometry {
    /// How many columns and rows fit in a box of `size`.
    pub(crate) fn grid(self, size: (f32, f32)) -> (u16, u16) {
        let fit = |room: f32, cell: f32| ((room - 2.0 * MARGIN) / cell).floor().max(1.0) as u16;
        (fit(size.0, self.width), fit(size.1, self.height))
    }
}

/// The font of a normal, bold, italic or bold italic cell.
struct Faces {
    regular: Font,
    bold: Font,
    italic: Font,
    bold_italic: Font,
}

impl Faces {
    fn load(fonts: &mut FontCollection, families: &[String], size: f32) -> Option<Self> {
        let face = |fonts: &mut FontCollection, style: FontStyle| {
            let typeface = fonts.find_typefaces(families, style).into_iter().next()?;
            let mut font = Font::from_typeface(typeface, size);
            font.set_subpixel(true);
            font.set_edging(FontEdging::AntiAlias);
            font.set_hinting(FontHinting::None);
            Some(font)
        };
        Some(Self {
            regular: face(fonts, FontStyle::normal())?,
            bold: face(fonts, FontStyle::bold())?,
            italic: face(fonts, FontStyle::italic())?,
            bold_italic: face(fonts, FontStyle::bold_italic())?,
        })
    }

    fn pick(&self, flags: StyleFlags) -> &Font {
        match (
            flags.contains(StyleFlags::BOLD),
            flags.contains(StyleFlags::ITALIC),
        ) {
            (false, false) => &self.regular,
            (true, false) => &self.bold,
            (false, true) => &self.italic,
            (true, true) => &self.bold_italic,
        }
    }
}

/// The cell size of the first font of `families` at `size` px on a display scaled by `scale`: a glyph's advance and the
/// whole pixels above and below the baseline, rounded at the device's resolution, so a column and a row are a whole
/// number of device pixels.
pub(crate) fn measure(
    fonts: &mut FontCollection,
    families: &[String],
    size: f32,
    scale: f32,
) -> Option<Geometry> {
    let typeface = fonts
        .find_typefaces(families, FontStyle::normal())
        .into_iter()
        .next()?;
    let font = Font::from_typeface(typeface, size * scale);
    let (_, metrics) = font.metrics();
    let (advance, _) = font.measure_str("0", None);
    let ascent = (-metrics.ascent).ceil();
    let descent = metrics.descent.ceil();
    if advance <= 0.0 || ascent + descent <= 0.0 {
        return None;
    }
    Some(Geometry {
        width: advance.round().max(1.0) / scale,
        height: (ascent + descent) / scale,
        ascent: ascent / scale,
    })
}

/// Asks `fonts` for what the first measure and the first paint of a terminal ask it for: the regular, bold, italic and bold italic
/// face of `families` at `size`, and the cell metrics of the regular one at scale 1. Nothing is drawn; what is made stays in `fonts`.
pub(crate) fn warm(fonts: &mut FontCollection, families: &[String], size: f32) {
    let _ = Faces::load(fonts, families, size);
    let _ = measure(fonts, families, size, 1.0);
}

/// The screen of a terminal as one frame of the tree shows it: every row of the viewport, the selection and the cursor, read
/// under the session's lock at one moment. A paint draws from this and never from the session, so the bands of one picture and
/// a paint made to check them (which may come later, with the program still writing) all see the same screen.
pub(crate) struct Screen {
    columns: usize,
    rows: Vec<Vec<Cell>>,
    selection: Option<SelectionRange>,
    /// How far the view is scrolled back, in lines.
    offset: i64,
    /// The cursor's row, column and shape, when it is shown.
    cursor: Option<(usize, usize, CursorShape)>,
}

impl Screen {
    /// Reads the screen of `session` as it is now.
    pub(crate) fn of(session: &TerminalSession) -> Self {
        let core = session.core();
        let term = &core.term;
        let (columns, count) = (term.columns(), term.screen_lines());
        let rows = (0..count)
            .map(|row| {
                let mut cells = Vec::with_capacity(columns);
                read_row(term, row, &mut cells);
                cells
            })
            .collect();
        let cursor = term.cursor();
        let row = cursor.pos.row.0.max(0) as usize;
        Self {
            columns,
            rows,
            selection: term
                .selection
                .as_ref()
                .and_then(|selection| selection.to_range(term)),
            offset: term.display_offset() as i64,
            cursor: (cursor.content != CursorShape::Hidden && row < count).then_some((
                row,
                cursor.pos.col.0,
                cursor.content,
            )),
        }
    }
}

/// What a paint needs besides the grid.
#[derive(Clone)]
pub(crate) struct Painter {
    pub(crate) screen: Rc<Screen>,
    pub(crate) palette: TerminalPalette,
    pub(crate) families: Vec<String>,
    pub(crate) size: f32,
    pub(crate) geometry: Geometry,
    /// The terminal has the keyboard: the cursor is a block, not an outline.
    pub(crate) focused: bool,
}

/// A cell's glyph colour and the colour behind it, with reverse video and dimming applied.
struct Look {
    ink: Color,
    ground: Color,
    /// Nothing set the background, so nothing is painted under the cell.
    plain: bool,
}

fn look(cell: &Cell, palette: &TerminalPalette) -> Look {
    let bold = cell.flags.contains(StyleFlags::BOLD);
    let mut ink = palette.resolve(cell.foreground, Ground::Foreground, bold);
    let mut ground = palette.resolve(cell.background, Ground::Background, false);
    let mut plain = TerminalPalette::is_default(cell.background, Ground::Background);
    if cell.flags.contains(StyleFlags::INVERSE) {
        std::mem::swap(&mut ink, &mut ground);
        // Both are surfaces now: the translucent surface colour would let the other show through the glyph.
        ink = ink.with_a(255);
        ground = ground.with_a(255);
        plain = false;
    }
    if cell.flags.contains(StyleFlags::DIM) {
        ink = ink.with_a((f32::from(ink.a()) * 0.6) as u8);
    }
    Look { ink, ground, plain }
}

/// What a paint draws with: the canvas, the fonts for fallback, the four faces and the pen.
struct Draw<'a> {
    canvas: &'a Canvas,
    fonts: &'a FontCollection,
    faces: Faces,
    pen: Pen,
}

impl Painter {
    pub(crate) fn draw(&self, context: &mut FillRenderContext) {
        let Some(faces) = Faces::load(context.font_collection, &self.families, self.size) else {
            return;
        };
        let mut pen = Pen::default();
        pen.set_style(PaintStyle::Fill);
        pen.set_anti_alias(false);
        let mut draw = Draw {
            canvas: context.canvas,
            fonts: &*context.font_collection,
            faces,
            pen,
        };
        let screen = &*self.screen;
        let geometry = self.geometry;
        let columns = screen.columns;
        let selection = screen.selection;
        let offset = screen.offset;

        for (row, cells) in screen.rows.iter().enumerate() {
            let top = MARGIN + row as f32 * geometry.height;
            if top >= context.size.height {
                break;
            }
            self.backgrounds(&mut draw, cells, top);
            if let Some(range) = selection {
                let line = row as i64 - offset;
                let (first, last) = (i64::from(range.start.row.0), i64::from(range.end.row.0));
                if (first..=last).contains(&line) {
                    let from = if line == first { range.start.col.0 } else { 0 };
                    let to = if line == last {
                        range.end.col.0
                    } else {
                        columns - 1
                    };
                    if from <= to {
                        draw.pen.set_color(self.palette.selection);
                        let (left, right) = (self.x(from), self.x(to + 1));
                        draw.canvas.draw_rect(
                            SkRect::new(left, top, right, top + geometry.height),
                            &draw.pen,
                        );
                    }
                }
            }
            self.text(&mut draw, cells, top);
        }

        if let Some((row, column, shape)) = screen.cursor
            && let Some(cells) = screen.rows.get(row)
        {
            self.cursor(&mut draw, cells, (row, column), shape);
        }
    }

    fn x(&self, column: usize) -> f32 {
        MARGIN + column as f32 * self.geometry.width
    }

    fn fill(&self, draw: &mut Draw, colour: Color, from: usize, to: usize, top: f32) {
        draw.pen.set_color(colour);
        draw.canvas.draw_rect(
            SkRect::new(self.x(from), top, self.x(to), top + self.geometry.height),
            &draw.pen,
        );
    }

    /// The fills of cells that set a background, one rectangle to a run of one colour.
    fn backgrounds(&self, draw: &mut Draw, cells: &[Cell], top: f32) {
        let mut run: Option<(usize, Color)> = None;
        let mut column = 0;
        while column < cells.len() {
            let cell = &cells[column];
            if cell.spacer {
                column += 1;
                continue;
            }
            let look = look(cell, &self.palette);
            let continues = matches!(&run, Some((_, colour)) if *colour == look.ground);
            if look.plain || !continues {
                if let Some((start, colour)) = run.take() {
                    self.fill(draw, colour, start, column, top);
                }
            }
            if !look.plain && !continues {
                run = Some((column, look.ground));
            }
            column += if cell.wide { 2 } else { 1 };
        }
        if let Some((start, colour)) = run {
            self.fill(draw, colour, start, cells.len(), top);
        }
    }

    /// The glyphs of a row, in runs of one colour and one face, then the lines through and under them.
    fn text(&self, draw: &mut Draw, cells: &[Cell], top: f32) {
        let baseline = top + self.geometry.ascent;
        let mut run = Run::default();
        let mut column = 0;
        while column < cells.len() {
            let cell = &cells[column];
            if cell.spacer {
                column += 1;
                continue;
            }
            let look = look(cell, &self.palette);
            let faces = cell.flags & (StyleFlags::BOLD | StyleFlags::ITALIC);
            let shown = cell.shown();
            if !cell.flags.contains(StyleFlags::HIDDEN) && shown != ' ' {
                if !cell.wide && has_glyph(draw.faces.pick(faces), shown) {
                    let ink = Ink {
                        colour: look.ink,
                        faces,
                    };
                    if run.ink != Some(ink) {
                        run.flush(draw, baseline);
                        run.ink = Some(ink);
                    }
                    run.push(shown, &cell.marks, self.x(column));
                } else {
                    run.flush(draw, baseline);
                    self.fallback(draw, cell, look.ink, self.x(column), top);
                }
            }
            self.decorations(draw, cell, look.ink, column, top);
            column += if cell.wide { 2 } else { 1 };
        }
        run.flush(draw, baseline);
    }

    /// A glyph the grid's font has none of (or a double-width one), laid out by the text engine at its cell.
    fn fallback(&self, draw: &Draw, cell: &Cell, ink: Color, left: f32, top: f32) {
        let mut style = SkTextStyle::new();
        style.set_font_size(self.size);
        style.set_font_families(&self.families);
        style.set_color(ink);
        let mut builder = ParagraphBuilder::new(&ParagraphStyle::default(), draw.fonts.clone());
        builder.push_style(&style);
        let mut text = String::new();
        text.push(cell.shown());
        text.extend(&cell.marks);
        builder.add_text(&text);
        let mut paragraph = builder.build();
        paragraph.layout(f32::MAX);
        // The paragraph's own baseline sits where the grid's does.
        let drop = self.geometry.ascent - paragraph.alphabetic_baseline();
        paragraph.paint(draw.canvas, (left, top + drop));
    }

    /// Underline, double underline, and strikeout, in the glyph's colour.
    fn decorations(&self, draw: &mut Draw, cell: &Cell, ink: Color, column: usize, top: f32) {
        let underlined = cell.flags.intersects(StyleFlags::ALL_UNDERLINES);
        if !underlined && !cell.flags.contains(StyleFlags::STRIKEOUT) {
            return;
        }
        let thickness = (self.size / 14.0).max(1.0).round();
        let width = if cell.wide { 2.0 } else { 1.0 } * self.geometry.width;
        let left = self.x(column);
        let baseline = top + self.geometry.ascent;
        draw.pen.set_color(ink);
        let line = |y: f32| {
            draw.canvas
                .draw_rect(SkRect::new(left, y, left + width, y + thickness), &draw.pen);
        };
        if underlined {
            line((baseline + 1.0).round());
        }
        if cell.flags.contains(StyleFlags::DOUBLE_UNDERLINE) {
            line((baseline + 1.0 + 2.0 * thickness).round());
        }
        if cell.flags.contains(StyleFlags::STRIKEOUT) {
            line((top + self.geometry.height * 0.55).round());
        }
    }

    /// The cursor: a block in the cursor colour with its glyph in the surface colour while the terminal has the keyboard,
    /// an outline of the same box while it does not; an underline or a bar for the shapes a program may ask for.
    /// `at` is the cursor's row and column.
    fn cursor(&self, draw: &mut Draw, cells: &[Cell], at: (usize, usize), shape: CursorShape) {
        let (row, column) = at;
        let Some(cell) = cells.get(column) else {
            return;
        };
        let top = MARGIN + row as f32 * self.geometry.height;
        let left = self.x(column);
        let width = if cell.wide { 2.0 } else { 1.0 } * self.geometry.width;
        let height = self.geometry.height;
        draw.pen.set_color(self.palette.foreground);
        if !self.focused {
            // An outline drawn inside the cell.
            draw.pen.set_style(PaintStyle::Stroke);
            draw.pen.set_stroke_width(1.0);
            draw.canvas.draw_rect(
                SkRect::new(
                    left + 0.5,
                    top + 0.5,
                    left + width - 0.5,
                    top + height - 0.5,
                ),
                &draw.pen,
            );
            draw.pen.set_style(PaintStyle::Fill);
            return;
        }
        let bar = match shape {
            CursorShape::Underline => Some(SkRect::new(
                left,
                top + height - 2.0,
                left + width,
                top + height,
            )),
            CursorShape::Beam => Some(SkRect::new(left, top, left + 2.0, top + height)),
            _ => None,
        };
        if let Some(bar) = bar {
            draw.canvas.draw_rect(bar, &draw.pen);
            return;
        }
        draw.canvas.draw_rect(
            SkRect::new(left, top, left + width, top + height),
            &draw.pen,
        );
        let shown = cell.shown();
        if shown == ' ' || cell.flags.contains(StyleFlags::HIDDEN) {
            return;
        }
        let faces = cell.flags & (StyleFlags::BOLD | StyleFlags::ITALIC);
        if !cell.wide && has_glyph(draw.faces.pick(faces), shown) {
            let mut run = Run {
                ink: Some(Ink {
                    colour: self.palette.background.with_a(255),
                    faces,
                }),
                ..Run::default()
            };
            run.push(shown, &cell.marks, left);
            run.flush(draw, top + self.geometry.ascent);
        } else {
            self.fallback(draw, cell, self.palette.background.with_a(255), left, top);
        }
    }
}

/// Whether `font` has a glyph for `character`: ASCII always has one in a monospace face.
fn has_glyph(font: &Font, character: char) -> bool {
    if character.is_ascii() {
        return true;
    }
    let mut buffer = [0u8; 4];
    font.text_to_glyphs_vec(&*character.encode_utf8(&mut buffer))
        .iter()
        .all(|glyph| *glyph != 0)
}

/// The colour and the face glyphs of a run share.
#[derive(Clone, Copy, PartialEq)]
struct Ink {
    colour: Color,
    faces: StyleFlags,
}

/// Glyphs of one ink waiting to be drawn together.
#[derive(Default)]
struct Run {
    ink: Option<Ink>,
    text: String,
    positions: Vec<f32>,
}

impl Run {
    fn push(&mut self, character: char, marks: &[char], x: f32) {
        self.text.push(character);
        self.positions.push(x);
        for mark in marks {
            self.text.push(*mark);
            self.positions.push(x);
        }
    }

    /// Draws what is waiting and empties the run.
    fn flush(&mut self, draw: &mut Draw, baseline: f32) {
        if let Some(ink) = self.ink
            && !self.text.is_empty()
            && let Some(blob) = TextBlob::from_pos_text_h(
                &self.text,
                &self.positions,
                0.0,
                draw.faces.pick(ink.faces),
            )
        {
            draw.pen.set_color(ink.colour);
            draw.canvas
                .draw_text_blob(&blob, (0.0, baseline), &draw.pen);
        }
        self.text.clear();
        self.positions.clear();
    }
}
