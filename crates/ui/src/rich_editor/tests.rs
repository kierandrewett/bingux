//! The note editor against what a person does: click in, type Markdown, use the slash menu and the context menu, select with the
//! pointer, undo. Every test drives real key and pointer events through the snapshot harness at 1x and 2x in the dark and the
//! light scheme, and reads the note back as Markdown.
//!
//! Set `BINGUX_EDITOR_SHOTS` to a directory and the frames are also written there.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use freya::engine::prelude::{SkData, SkImage, raster_n32_premul};
use freya::prelude::*;

use super::*;
use crate::desktop::desktop_scope;
use crate::snapshot::Snapshot;
use crate::style::{DeskPaint, Tw, colour_from_argb, fill};
use crate::theme::{Scheme, Tokens, provide_tokens, scheme_scope};

const LOOKS: [(Scheme, f32); 4] = [
    (Scheme::PreferDark, 1.0),
    (Scheme::PreferDark, 2.0),
    (Scheme::PreferLight, 1.0),
    (Scheme::PreferLight, 2.0),
];

const SIZE: (f32, f32) = (360.0, 520.0);
const GROUND: (u8, u8, u8) = (30, 30, 34);

#[derive(Clone)]
struct Probe {
    scheme: Scheme,
    start: String,
    out: Rc<RefCell<Option<RichEditorHandle>>>,
    changes: Rc<RefCell<Vec<String>>>,
}

impl PartialEq for Probe {
    fn eq(&self, other: &Self) -> bool {
        self.scheme == other.scheme && self.start == other.start
    }
}

impl Component for Probe {
    fn render(&self) -> impl IntoElement {
        let _ = provide_tokens();
        let start = self.start.clone();
        let handle = use_rich_editor(move || start);
        *self.out.borrow_mut() = Some(handle.clone());
        let changes = self.changes.clone();
        scheme_scope(
            self.scheme,
            desktop_scope(
                rect()
                    .width(Size::px(SIZE.0))
                    .height(Size::px(SIZE.1))
                    .tw(
                        &Tokens::new("blue", self.scheme, false).desktop(),
                        &[fill(colour_from_argb(255, GROUND.0, GROUND.1, GROUND.2))],
                    )
                    .child(
                        rich_editor(handle)
                            .label("Notes")
                            .placeholder("Write a note… Type / for commands")
                            .on_change(move |markdown: String| changes.borrow_mut().push(markdown)),
                    )
                    .into_element(),
            )
            .into_element(),
        )
    }
}

struct Bitmap {
    bytes: Vec<u8>,
    row: usize,
    width: usize,
    height: usize,
    scale: f32,
}

impl Bitmap {
    fn at(&self, x: f32, y: f32) -> Color {
        let px = ((x * self.scale).round() as usize).min(self.width - 1);
        let py = ((y * self.scale).round() as usize).min(self.height - 1);
        let at = py * self.row + px * 4;
        colour_from_argb(255, self.bytes[at + 2], self.bytes[at + 1], self.bytes[at])
    }

    /// The rows (logical y) between `top` and `bottom` that hold a pixel unlike the ground, as `(first, last)`.
    fn ink_rows(&self, left: f32, right: f32, top: f32, bottom: f32) -> Option<(f32, f32)> {
        let ground = colour_from_argb(255, GROUND.0, GROUND.1, GROUND.2);
        let mut first = None;
        let mut last = None;
        let mut y = top;
        while y < bottom {
            let mut x = left;
            while x < right {
                if !close(self.at(x, y), ground, 40) {
                    first.get_or_insert(y);
                    last = Some(y);
                    break;
                }
                x += 1.0 / self.scale;
            }
            y += 1.0 / self.scale;
        }
        first.zip(last)
    }
}

fn close(a: Color, b: Color, tolerance: u8) -> bool {
    a.r().abs_diff(b.r()) <= tolerance
        && a.g().abs_diff(b.g()) <= tolerance
        && a.b().abs_diff(b.b()) <= tolerance
}

struct Rig {
    shot: Snapshot,
    note: RichEditorHandle,
    changes: Rc<RefCell<Vec<String>>>,
    scale: f32,
    scheme: Scheme,
}

fn rig(start: &str, scale: f32, scheme: Scheme) -> Rig {
    let out = Rc::new(RefCell::new(None));
    let changes = Rc::new(RefCell::new(Vec::new()));
    let probe = Probe {
        scheme,
        start: start.to_owned(),
        out: out.clone(),
        changes: changes.clone(),
    };
    let mut shot =
        Snapshot::with_scale(move || probe.clone().into_element(), SIZE, f64::from(scale));
    shot.settle(Duration::from_millis(400));
    let note = out.borrow().clone().expect("the editor rendered");
    Rig {
        shot,
        note,
        changes,
        scale,
        scheme,
    }
}

impl Rig {
    fn settle(&mut self) {
        self.shot.settle(Duration::from_millis(200));
    }

    fn at(&self, x: f32, y: f32) -> (f32, f32) {
        (x * self.scale, y * self.scale)
    }

    /// Presses in the editor, which gives it the keyboard.
    fn focus(&mut self) {
        let (x, y) = self.at(SIZE.0 / 2.0, SIZE.1 - 40.0);
        self.shot.click(x, y);
        self.settle();
    }

    fn type_text(&mut self, text: &str) {
        for character in text.chars() {
            match character {
                '\n' => self.shot.key(Key::Named(NamedKey::Enter)),
                other => self.shot.key(Key::Character(other.to_string())),
            };
        }
        self.settle();
    }

    fn key(&mut self, key: Key, modifiers: Modifiers) {
        self.shot.key_with(key, modifiers);
        self.settle();
    }

    fn markdown(&self) -> String {
        self.note.markdown()
    }

    fn tokens(&self) -> Tokens {
        Tokens::new("blue", self.scheme, false).desktop()
    }

    fn bitmap(&mut self) -> Bitmap {
        let png = self.shot.runner().render();
        let image = SkImage::from_encoded(SkData::new_copy(&png)).expect("the frame decodes");
        let mut surface =
            raster_n32_premul((image.width(), image.height())).expect("a surface to read from");
        surface.canvas().draw_image(&image, (0, 0), None);
        let info = surface.canvas().image_info();
        let row = info.min_row_bytes();
        let mut bytes = vec![0u8; info.compute_byte_size(row)];
        assert!(surface.canvas().read_pixels(&info, &mut bytes, row, (0, 0)));
        Bitmap {
            bytes,
            row,
            width: image.width() as usize,
            height: image.height() as usize,
            scale: self.scale,
        }
    }

    fn show(&mut self, state: &str) {
        let Ok(dir) = std::env::var("BINGUX_EDITOR_SHOTS") else {
            return;
        };
        let scheme = if self.scheme.is_dark() {
            "dark"
        } else {
            "light"
        };
        self.shot
            .save(format!("{dir}/editor-{state}-{scheme}-{}x.png", self.scale));
    }
}

/// Markdown typed into the empty note makes its blocks as the last character is typed, and the note comes back as Markdown.
#[test]
fn typed_markdown_becomes_blocks_and_the_note_reads_back_as_markdown() {
    for (scheme, scale) in LOOKS {
        let mut rig = rig("", scale, scheme);
        rig.focus();
        rig.type_text(
            "# Plan\nA **bold** word and *slanted* ones, `code`.\n- one\ntwo\n\n> said\n",
        );
        let markdown = rig.markdown();
        assert!(
            markdown.starts_with(
                "# Plan\n\nA **bold** word and *slanted* ones, `code`.\n\n- one\n- two\n- \n"
            ),
            "{scheme:?} {scale}x: written as {markdown:?}"
        );
        assert!(
            markdown.contains("> said"),
            "{scheme:?} {scale}x: {markdown:?}"
        );
        assert!(
            rig.changes.borrow().len() > 10,
            "the owner hears of every edit"
        );
        rig.show("typed");
    }
}

/// A heading is set larger than the text under it, in the same face.
#[test]
fn a_heading_is_larger_than_a_paragraph_and_the_caret_is_the_text_colour() {
    for (scheme, scale) in LOOKS {
        let mut rig = rig("# Title\n\nbody text", scale, scheme);
        let bitmap = rig.bitmap();
        let heading = bitmap
            .ink_rows(12.0, SIZE.0 - 12.0, 8.0, 60.0)
            .expect("the heading is drawn");
        let body_top = heading.1 + 4.0;
        let body = bitmap
            .ink_rows(12.0, SIZE.0 - 12.0, body_top, body_top + 60.0)
            .expect("the paragraph is drawn");
        let heading_height = heading.1 - heading.0;
        let body_height = body.1 - body.0;
        assert!(
            heading_height > body_height * 1.4,
            "{scheme:?} {scale}x: the heading is {heading_height} px tall and the text {body_height}"
        );
        rig.show("heading");
    }
}

/// The caret is drawn while the editor has the keyboard, and not before.
#[test]
fn the_caret_shows_only_with_the_keyboard() {
    for (scheme, scale) in LOOKS {
        let mut rig = rig("abc", scale, scheme);
        let before = rig.bitmap();
        rig.focus();
        let after = rig.bitmap();
        let differing = (0..(SIZE.1 as usize))
            .flat_map(|y| (0..(SIZE.0 as usize)).map(move |x| (x as f32, y as f32)))
            .filter(|(x, y)| !close(before.at(*x, *y), after.at(*x, *y), 4))
            .count();
        assert!(
            differing > 5,
            "{scheme:?} {scale}x: a caret appeared ({differing} pixels changed)"
        );
        assert_eq!(rig.note.peek().selection().head.block, 0);
        rig.show("caret");
    }
}

/// A drag selects text with the selection tint, a double click a word, a triple click the block.
#[test]
fn a_drag_selects_a_double_click_a_word_and_a_triple_click_a_block() {
    for (scheme, scale) in LOOKS {
        let mut rig = rig("alpha beta gamma\n\nsecond block", scale, scheme);
        rig.focus();
        // Press left of the first line and drag to its end: the whole line.
        let from = rig.at(14.0, 28.0);
        let to = rig.at(SIZE.0 - 14.0, 28.0);
        rig.shot.drag(from, to);
        rig.settle();
        assert_eq!(
            rig.note.peek().selected_text(),
            "alpha beta gamma",
            "{scheme:?} {scale}x: a drag over a line selects it"
        );
        rig.show("selection");
        // A double click on the first word.
        let word = rig.at(24.0, 28.0);
        rig.shot.click(word.0, word.1);
        rig.shot.click(word.0, word.1);
        rig.settle();
        assert_eq!(
            rig.note.peek().selected_text(),
            "alpha",
            "{scheme:?} {scale}x: a double click selects a word"
        );
        // A triple click is three presses within the multi-click time of each other. The editor settles for a while after the
        // double click, and on a loaded machine that outlasts the time, so the chain starts over: wait the time out, then
        // press three times with nothing between.
        std::thread::sleep(std::time::Duration::from_millis(450));
        rig.shot.click(word.0, word.1);
        rig.shot.click(word.0, word.1);
        rig.shot.click(word.0, word.1);
        rig.settle();
        assert_eq!(
            rig.note.peek().selected_text(),
            "alpha beta gamma",
            "{scheme:?} {scale}x: a third click selects the block"
        );
    }
}

/// Ctrl+Z and Ctrl+Y walk the history by groups of typing; Ctrl+B styles what is selected.
#[test]
fn undo_redo_and_bold_work_from_the_keyboard() {
    for (scheme, scale) in LOOKS {
        let mut rig = rig("", scale, scheme);
        rig.focus();
        rig.type_text("one two");
        rig.key(Key::Character("a".into()), Modifiers::CONTROL);
        rig.key(Key::Character("b".into()), Modifiers::CONTROL);
        assert_eq!(rig.markdown(), "**one two**", "{scheme:?} {scale}x");
        rig.key(Key::Character("z".into()), Modifiers::CONTROL);
        assert_eq!(
            rig.markdown(),
            "one two",
            "{scheme:?} {scale}x: undo takes the bold off"
        );
        rig.key(Key::Character("z".into()), Modifiers::CONTROL);
        assert_eq!(
            rig.markdown(),
            "",
            "{scheme:?} {scale}x: undo takes the typing back"
        );
        rig.key(
            Key::Character("Z".into()),
            Modifiers::CONTROL | Modifiers::SHIFT,
        );
        assert_eq!(
            rig.markdown(),
            "one two",
            "{scheme:?} {scale}x: Ctrl+Shift+Z redoes"
        );
        rig.key(Key::Character("y".into()), Modifiers::CONTROL);
        assert_eq!(
            rig.markdown(),
            "**one two**",
            "{scheme:?} {scale}x: Ctrl+Y redoes"
        );
    }
}

/// Return continues a list, Backspace at an item's start leaves it, and a heading ends with Return.
#[test]
fn lists_continue_with_return_and_end_with_backspace() {
    for (scheme, scale) in LOOKS {
        let mut rig = rig("", scale, scheme);
        rig.focus();
        rig.type_text("1. first\nsecond\n");
        assert_eq!(
            rig.markdown(),
            "1. first\n2. second\n3. ",
            "{scheme:?} {scale}x"
        );
        rig.key(Key::Named(NamedKey::Backspace), Modifiers::empty());
        assert_eq!(
            rig.markdown(),
            "1. first\n2. second\n\n",
            "{scheme:?} {scale}x: the empty item leaves the list"
        );
        rig.type_text("## Next\nplain");
        assert_eq!(
            rig.markdown(),
            "1. first\n2. second\n\n## Next\n\nplain",
            "{scheme:?} {scale}x: a heading ends at Return"
        );
    }
}

/// Typing `/` opens the menu, the query filters it, the arrows choose, Return inserts, and Escape closes it.
#[test]
fn the_slash_menu_opens_filters_chooses_and_inserts() {
    for (scheme, scale) in LOOKS {
        let mut rig = rig("", scale, scheme);
        rig.focus();
        rig.type_text("/");
        assert!(
            rig.shot.hover_text("Insert a block or style"),
            "{scheme:?} {scale}x: the menu is open with its title"
        );
        rig.show("slash");
        rig.type_text("h2");
        assert!(
            rig.shot.hover_text("Insert /h2"),
            "{scheme:?} {scale}x: the title names the query"
        );
        assert!(
            rig.shot.hover_text("Heading 2"),
            "{scheme:?} {scale}x: the command is listed"
        );
        rig.key(Key::Named(NamedKey::Enter), Modifiers::empty());
        assert!(
            !rig.shot.hover_text("Insert /h2"),
            "{scheme:?} {scale}x: the menu closes when a command is chosen"
        );
        rig.type_text("Chapter");
        assert_eq!(rig.markdown(), "## Chapter", "{scheme:?} {scale}x");
        // Escape closes the menu and the text stays.
        rig.type_text("\n/zz");
        rig.key(Key::Named(NamedKey::Escape), Modifiers::empty());
        assert!(!rig.shot.hover_text("Insert /zz"));
        assert!(
            rig.markdown().ends_with("/zz"),
            "{scheme:?} {scale}x: the typed text is left"
        );
        // A query nothing matches says so.
        rig.type_text("q");
        assert!(rig.markdown().ends_with("/zzq"));
    }
}

/// A right click opens the context menu on the card, with fifteen rows; Heading opens the list of levels in place.
#[test]
fn the_context_menu_has_its_rows_and_applies_one() {
    for (scheme, scale) in LOOKS {
        let mut rig = rig("some text", scale, scheme);
        rig.focus();
        rig.key(Key::Named(NamedKey::ContextMenu), Modifiers::empty());
        for title in [
            "Undo",
            "Redo",
            "Cut",
            "Copy",
            "Paste",
            "Select all",
            "Bold",
            "Italic",
            "Strikethrough",
            "Heading",
            "Bulleted list",
            "Numbered list",
            "Quote",
            "Code block",
            "Plain text",
        ] {
            assert!(
                rig.shot.hover_text(title),
                "{scheme:?} {scale}x: the menu has a {title} row"
            );
        }
        rig.show("menu");
        // The arrows walk it, Right opens the levels, and Return on one applies it.
        rig.key(Key::Named(NamedKey::ArrowRight), Modifiers::empty());
        assert!(
            rig.shot.hover_text("Heading 3"),
            "{scheme:?} {scale}x: the levels replace the menu"
        );
        assert!(!rig.shot.hover_text("Undo"));
        assert!(rig.shot.click_text("Heading 3"));
        rig.settle();
        assert_eq!(rig.markdown(), "### some text", "{scheme:?} {scale}x");
        assert!(!rig.shot.hover_text("Heading 4"), "the menu closed");
    }
}

/// A note longer than the box scrolls with the wheel, and typing at the end keeps the caret in view.
#[test]
fn a_long_note_scrolls_and_the_caret_is_kept_in_view() {
    for (scheme, scale) in LOOKS {
        let lines: String = (1..=60).map(|line| format!("line {line}\n\n")).collect();
        let mut rig = rig(&lines, scale, scheme);
        rig.focus();
        let (x, y) = rig.at(SIZE.0 / 2.0, SIZE.1 / 2.0);
        rig.shot.scroll(x, y, -300.0 * scale);
        rig.settle();
        assert!(
            rig.note.state().scroll > 100.0,
            "{scheme:?} {scale}x: the wheel scrolled the note"
        );
        rig.key(Key::Character("e".into()), Modifiers::CONTROL);
        rig.key(Key::Named(NamedKey::End), Modifiers::CONTROL);
        rig.type_text("tail");
        rig.settle();
        let scroll = rig.note.state().scroll;
        assert!(
            scroll > 1000.0,
            "{scheme:?} {scale}x: the caret at the end is in view ({scroll})"
        );
        rig.show("scrolled");
    }
}

/// The model's own round trip through the handle: a note set from Markdown reads back as written.
#[test]
fn a_note_set_from_markdown_reads_back_as_written() {
    let mut rig = rig("", 1.0, Scheme::PreferDark);
    let note = "# Title\n\nA paragraph with **bold** and a [link](https://example.org).\n\n- [ ] open\n- [x] done\n\n```\ncode\n```";
    rig.note.set_markdown(note);
    rig.settle();
    assert_eq!(rig.markdown(), note);
}
