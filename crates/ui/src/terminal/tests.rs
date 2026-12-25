//! The terminal against what a person does with one: output arrives and is drawn, keys reach the program, a drag selects,
//! the wheel scrolls, and a program that asks for the mouse gets it. Every view test drives the real key and pointer events
//! through the snapshot harness at 1x and 2x in the dark and the light scheme; the session tests run a real program on a
//! pseudo-terminal; the embed test runs the view in a root on a thread of its own, with its input on a worker.
//!
//! Set `BINGUX_TERMINAL_SHOTS` to a directory and every frame is also written there.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::ThreadId;
use std::time::{Duration, Instant};

use freya::engine::prelude::{SkData, SkImage, raster_n32_premul};
use freya::prelude::*;

use super::*;
use crate::desktop::desktop_scope;
use crate::snapshot::Snapshot;
use crate::style::{Tw, colour_from_argb, fill};
use crate::surface::over;
use crate::theme::{Scheme, Tokens, provide_tokens, scheme_scope};

/// The looks every view test is run in: both schemes, at 1x and 2x.
const LOOKS: [(Scheme, f32); 4] = [
    (Scheme::PreferDark, 1.0),
    (Scheme::PreferDark, 2.0),
    (Scheme::PreferLight, 1.0),
    (Scheme::PreferLight, 2.0),
];

/// The colour under the terminal: the terminal paints no background, so a cell that sets none shows this.
/// The room the embed root gives the terminal.
const EMBED_SIZE: (f32, f32) = (320.0, 160.0);
const GROUND: (u8, u8, u8) = (40, 60, 80);

// ---- A backend with no program ---------------------------------------------

/// What a test learns of a backend.
#[derive(Default)]
struct Seen {
    /// Every byte the view sent.
    written: Vec<u8>,
    /// Every size the grid was given.
    sizes: Vec<(u16, u16)>,
    ran_on: Option<ThreadId>,
}

/// A backend that prints `script` and then echoes what it is sent, with a line end as a terminal turns it.
struct Loopback {
    script: Vec<u8>,
    echo: bool,
    seen: Arc<Mutex<Seen>>,
}

impl TerminalBackend for Loopback {
    fn run(self: Box<Self>, io: BackendIo) {
        self.seen.lock().unwrap().ran_on = Some(std::thread::current().id());
        io.output.started(Some(1));
        if !self.script.is_empty() {
            io.output.bytes(self.script.clone());
        }
        for message in io.input {
            match message {
                BackendInput::Bytes(data) => {
                    self.seen.lock().unwrap().written.extend(&data);
                    if self.echo {
                        let echoed: Vec<u8> = data
                            .iter()
                            .flat_map(|byte| match byte {
                                b'\r' => vec![b'\r', b'\n'],
                                other => vec![*other],
                            })
                            .collect();
                        io.output.bytes(echoed);
                    }
                }
                BackendInput::Resize { columns, rows } => {
                    self.seen.lock().unwrap().sizes.push((columns, rows));
                }
                BackendInput::Close => break,
            }
        }
    }
}

fn loopback(script: &str, echo: bool) -> (TerminalSession, Arc<Mutex<Seen>>) {
    let seen = Arc::new(Mutex::new(Seen::default()));
    let backend = Loopback {
        script: script.as_bytes().to_vec(),
        echo,
        seen: seen.clone(),
    };
    (TerminalSession::with_backend(backend, 80, 24, 1000), seen)
}

/// Waits for `done`, polling; the session's threads need a moment.
fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while Instant::now() < end {
        if done() {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("gave up waiting for {what}");
}

// ---- The view in a snapshot -------------------------------------------------

#[derive(Clone)]
struct Probe {
    session: TerminalSession,
    scheme: Scheme,
    measured: Rc<Cell<Option<CellSize>>>,
    size: (f32, f32),
}

impl PartialEq for Probe {
    fn eq(&self, other: &Self) -> bool {
        self.session == other.session && self.scheme == other.scheme && self.size == other.size
    }
}

impl Component for Probe {
    fn render(&self) -> impl IntoElement {
        let _ = provide_tokens();
        let measured = self.measured.clone();
        scheme_scope(
            self.scheme,
            desktop_scope(
                rect()
                    .width(Size::px(self.size.0))
                    .height(Size::px(self.size.1))
                    .tw(
                        &Tokens::new("blue", self.scheme, false).desktop(),
                        &[fill(colour_from_argb(255, GROUND.0, GROUND.1, GROUND.2))],
                    )
                    .child(
                        terminal(self.session.clone())
                            .label("Terminal")
                            .on_measured(move |size: CellSize| measured.set(Some(size))),
                    )
                    .into_element(),
            )
            .into_element(),
        )
    }
}

/// A decoded frame, read in logical pixels.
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
}

fn close(a: Color, b: Color, tolerance: u8) -> bool {
    a.r().abs_diff(b.r()) <= tolerance
        && a.g().abs_diff(b.g()) <= tolerance
        && a.b().abs_diff(b.b()) <= tolerance
}

struct Rig {
    clipboard: crate::controls::select_text::test_clipboard::Memory,
    shot: Snapshot,
    session: TerminalSession,
    seen: Arc<Mutex<Seen>>,
    measured: Rc<Cell<Option<CellSize>>>,
    scale: f32,
    scheme: Scheme,
    size: (f32, f32),
}

fn rig(script: &str, echo: bool, size: (f32, f32), scale: f32, scheme: Scheme) -> Rig {
    let (session, seen) = loopback(script, echo);
    rig_for(session, seen, size, scale, scheme)
}

fn rig_for(
    session: TerminalSession,
    seen: Arc<Mutex<Seen>>,
    size: (f32, f32),
    scale: f32,
    scheme: Scheme,
) -> Rig {
    let measured = Rc::new(Cell::new(None));
    let probe = Probe {
        session: session.clone(),
        scheme,
        measured: measured.clone(),
        size,
    };
    let mut shot =
        Snapshot::with_scale(move || probe.clone().into_element(), size, f64::from(scale));
    let clipboard = crate::controls::select_text::test_clipboard::install();
    shot.settle(Duration::from_millis(300));
    let mut rig = Rig {
        clipboard,
        shot,
        session,
        seen,
        measured,
        scale,
        scheme,
        size,
    };
    rig.settle();
    rig
}

impl Rig {
    /// Runs frames until the session's output has been drawn.
    fn settle(&mut self) {
        self.shot.settle(Duration::from_millis(700));
    }

    fn cell(&self) -> CellSize {
        self.measured.get().expect("the view measured its cell")
    }

    fn tokens(&self) -> Tokens {
        Tokens::new("blue", self.scheme, false).desktop()
    }

    fn palette(&self) -> TerminalPalette {
        TerminalPalette::desktop(&self.tokens())
    }

    /// The logical rectangle of a cell, as `(left, top, right, bottom)`.
    fn rect_of(&self, column: usize, row: usize) -> (f32, f32, f32, f32) {
        let cell = self.cell();
        let left = 1.0 + column as f32 * cell.width;
        let top = 1.0 + row as f32 * cell.height;
        (left, top, left + cell.width, top + cell.height)
    }

    fn centre_of(&self, column: usize, row: usize) -> (f32, f32) {
        let (left, top, right, bottom) = self.rect_of(column, row);
        ((left + right) / 2.0, (top + bottom) / 2.0)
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

    /// The darkest pixel of the cell, by its red channel.
    fn darkest(&mut self, column: usize, row: usize) -> u8 {
        let (left, top, right, bottom) = self.rect_of(column, row);
        let bitmap = self.bitmap();
        let step = 1.0 / self.scale;
        let mut least = 255;
        let mut y = top;
        while y < bottom {
            let mut x = left;
            while x < right {
                least = least.min(bitmap.at(x, y).r());
                x += step;
            }
            y += step;
        }
        least
    }

    /// Whether some pixel of the cell is within `tolerance` of `want`.
    fn has_ink(&mut self, column: usize, row: usize, want: Color, tolerance: u8) -> bool {
        let (left, top, right, bottom) = self.rect_of(column, row);
        let bitmap = self.bitmap();
        let step = 1.0 / self.scale;
        let mut y = top;
        while y < bottom {
            let mut x = left;
            while x < right {
                if close(bitmap.at(x, y), want, tolerance) {
                    return true;
                }
                x += step;
            }
            y += step;
        }
        false
    }

    fn ground(&self) -> Color {
        colour_from_argb(255, GROUND.0, GROUND.1, GROUND.2)
    }

    /// Pointer input is in the runner's physical pixels.
    fn at(&self, point: (f32, f32)) -> (f32, f32) {
        (point.0 * self.scale, point.1 * self.scale)
    }

    fn click_cell(&mut self, column: usize, row: usize) {
        let point = self.at(self.centre_of(column, row));
        self.shot.click(point.0, point.1);
        self.settle();
    }

    fn type_text(&mut self, text: &str) {
        for character in text.chars() {
            self.shot.key(Key::Character(character.to_string()));
        }
        self.settle();
    }

    fn written(&self) -> Vec<u8> {
        self.seen.lock().unwrap().written.clone()
    }

    fn show(&mut self, state: &str) {
        let Ok(dir) = std::env::var("BINGUX_TERMINAL_SHOTS") else {
            return;
        };
        let scheme = if self.scheme.is_dark() {
            "dark"
        } else {
            "light"
        };
        self.shot.save(format!(
            "{dir}/terminal-{state}-{scheme}-{}x.png",
            self.scale
        ));
    }
}

const SIZE: (f32, f32) = (400.0, 240.0);

/// The grid is as large as the room allows in whole cells, one pixel of margin on each side, and the program is told.
#[test]
fn the_grid_fills_the_room_in_whole_cells_and_the_program_is_told() {
    for (scheme, scale) in LOOKS {
        let rig = rig("", false, SIZE, scale, scheme);
        let cell = rig.cell();
        let want_columns = ((SIZE.0 - 2.0) / cell.width).floor() as u16;
        let want_rows = ((SIZE.1 - 2.0) / cell.height).floor() as u16;
        assert_eq!(
            rig.session.size(),
            (want_columns, want_rows),
            "{scheme:?} {scale}x: a cell is {} by {}",
            cell.width,
            cell.height
        );
        wait_for("the resize to reach the program", || {
            rig.seen.lock().unwrap().sizes.last() == Some(&(want_columns, want_rows))
        });
    }
}

/// `Bingux.colorscheme`: the base colours, the intense ones for bold, the surface's own for the rest, true colour as sent.
#[test]
fn text_is_drawn_in_the_schemes_colours_and_no_background_is_painted() {
    let script = "plain \x1b[31mred\x1b[0m \x1b[1;32mgreen\x1b[0m \x1b[44m  \x1b[0m \x1b[38;2;10;200;30mtrue\x1b[0m";
    for (scheme, scale) in LOOKS {
        let mut rig = rig(script, false, SIZE, scale, scheme);
        let palette = rig.palette();
        // "plain red green ": the letters of `red` are columns 6 to 8, `green` 10 to 14 (bold: intense green).
        assert!(
            rig.has_ink(0, 0, palette.foreground, 24),
            "{scheme:?} {scale}x: `p` in the text colour"
        );
        assert!(
            rig.has_ink(6, 0, palette.indexed(1, false), 24),
            "{scheme:?} {scale}x: red is the scheme's red"
        );
        assert!(
            rig.has_ink(10, 0, palette.indexed(2, true), 24),
            "{scheme:?} {scale}x: bold green is the intense green"
        );
        assert!(
            rig.has_ink(22, 0, colour_from_argb(255, 10, 200, 30), 24),
            "{scheme:?} {scale}x: true colour is drawn as sent"
        );
        // A cell with a background of its own paints it: the scheme's blue.
        let (x, y) = rig.centre_of(16, 0);
        let blue = palette.indexed(4, false);
        assert!(
            close(rig.bitmap().at(x, y), blue, 2),
            "{scheme:?} {scale}x: a blue cell is the scheme's blue"
        );
        // A cell that sets none shows what is behind the terminal.
        let (x, y) = rig.centre_of(40, 3);
        let ground = rig.ground();
        assert!(
            close(rig.bitmap().at(x, y), ground, 1),
            "{scheme:?} {scale}x: an empty cell paints nothing"
        );
        rig.show("colours");
    }
}

/// A block in the cursor colour while the terminal has the keyboard, an outline of the same cell while it has not.
#[test]
fn the_cursor_is_a_block_with_the_keyboard_and_an_outline_without() {
    for (scheme, scale) in LOOKS {
        let mut rig = rig("abc", true, SIZE, scale, scheme);
        let palette = rig.palette();
        let ground = rig.ground();
        let (cx, cy) = rig.centre_of(3, 0);
        let (left, top, _, _) = rig.rect_of(3, 0);
        let inside = rig.bitmap().at(cx, cy);
        assert!(
            close(inside, ground, 1),
            "{scheme:?} {scale}x: the cursor is hollow before the terminal has the keyboard"
        );
        let edge = rig.bitmap().at(left + 0.25, cy);
        assert!(
            close(edge, palette.foreground, 8),
            "{scheme:?} {scale}x: its outline is the text colour"
        );
        rig.show("cursor-outline");
        // Press in the terminal: it takes the keyboard and the cursor fills.
        rig.click_cell(20, 5);
        let filled = rig.bitmap().at(cx, cy);
        assert!(
            close(filled, palette.foreground, 2),
            "{scheme:?} {scale}x: the focused cursor is a block, drew {filled:?}"
        );
        assert!(
            close(
                rig.bitmap().at(left + 0.25, top + 0.25),
                palette.foreground,
                2
            ),
            "{scheme:?} {scale}x: the block fills its corner"
        );
        rig.show("cursor-block");
        // A cursor on a letter: the glyph is drawn in the surface colour over the block.
        rig.session.write(b"\x1b[D");
        rig.settle();
        // The block is the text colour (250); the letter cut out of it is the dark surface colour, antialiased on thin strokes.
        let darkest = rig.darkest(2, 0);
        assert!(
            darkest < 190,
            "{scheme:?} {scale}x: the letter under the block is dark, the darkest pixel is {darkest}"
        );
    }
}

/// Every key goes to the program, and what it echoes comes back to the screen: typing, Return, Tab and Escape.
#[test]
fn keys_reach_the_program_and_its_echo_is_drawn() {
    for (scheme, scale) in LOOKS {
        let mut rig = rig("$ ", true, SIZE, scale, scheme);
        rig.click_cell(10, 4);
        rig.type_text("ls");
        rig.shot.key(Key::Named(NamedKey::Enter));
        rig.shot.key(Key::Named(NamedKey::Tab));
        rig.shot.key(Key::Named(NamedKey::Escape));
        rig.shot
            .key_with(Key::Character("c".into()), Modifiers::CONTROL);
        rig.shot.key(Key::Named(NamedKey::ArrowUp));
        rig.settle();
        assert_eq!(
            rig.written(),
            b"ls\r\t\x1b\x03\x1b[A",
            "{scheme:?} {scale}x: the program is sent exactly what was typed"
        );
        let text = rig.session.screen_text();
        assert!(
            text.starts_with("$ ls"),
            "{scheme:?} {scale}x: the echo is on the screen: {text:?}"
        );
        rig.show("typed");
    }
}

/// Ctrl+Shift+C copies the selection and Ctrl+Shift+V pastes it, the program getting it as typed.
#[test]
fn ctrl_shift_c_copies_the_selection_and_ctrl_shift_v_pastes_it() {
    for (scheme, scale) in LOOKS {
        let mut rig = rig("copy me\r\n", true, SIZE, scale, scheme);
        let quarter = rig.cell().width / 4.0;
        let (first_x, y) = rig.centre_of(0, 0);
        let (last_x, _) = rig.centre_of(5, 0);
        let from = rig.at((first_x - quarter, y));
        let to = rig.at((last_x + quarter, y));
        rig.shot.drag(from, to);
        rig.settle();
        let both = Modifiers::CONTROL | Modifiers::SHIFT;
        rig.shot.key_with(Key::Character("C".into()), both);
        rig.settle();
        assert_eq!(
            rig.clipboard.text(),
            "copy m",
            "{scheme:?} {scale}x: the clipboard has the selected cells"
        );
        rig.shot.key_with(Key::Character("V".into()), both);
        rig.settle();
        assert_eq!(
            rig.written(),
            b"copy m",
            "{scheme:?} {scale}x: the paste is sent as typed"
        );
        assert!(
            rig.session.selected_text().is_none(),
            "{scheme:?} {scale}x: typing drops the selection"
        );
    }
}

/// A press and drag selects with the tint laid over the cells and their text colours kept; a double click selects a word.
#[test]
fn a_drag_selects_with_a_tint_that_keeps_the_text_colours_and_a_double_click_selects_a_word() {
    for (scheme, scale) in LOOKS {
        let mut rig = rig("one two-three four\r\n", false, SIZE, scale, scheme);
        let palette = rig.palette();
        // From the left half of `t` to the right half of `h`.
        let quarter = rig.cell().width / 4.0;
        let (left_x, y) = rig.centre_of(4, 0);
        let (right_x, _) = rig.centre_of(9, 0);
        let from = rig.at((left_x - quarter, y));
        let to = rig.at((right_x + quarter, y));
        rig.shot.drag(from, to);
        rig.settle();
        assert_eq!(
            rig.session.selected_text().as_deref(),
            Some("two-th"),
            "{scheme:?} {scale}x: the drag selects the cells it crossed"
        );
        // An empty cell in the selection shows the tint over the ground; the letters keep the text colour.
        let tint = over(palette.selection, rig.ground());
        let (_, _, right, bottom) = rig.rect_of(7, 0);
        let sample = rig.bitmap().at(right - 1.5, bottom - 1.5);
        assert!(
            close(sample, tint, 6),
            "{scheme:?} {scale}x: the selection tints the cells: drew {sample:?}, wanted {tint:?} (tint {:?}, ground {:?})",
            palette.selection,
            rig.ground()
        );
        assert!(
            rig.has_ink(5, 0, palette.foreground, 24),
            "{scheme:?} {scale}x: selected text keeps its colour"
        );
        rig.show("selection");
        // A click elsewhere drops it.
        rig.click_cell(30, 8);
        assert!(rig.session.selected_text().is_none());
        // A double click is a word: `two-three` is one, as the dash is a word character.
        let point = rig.at(rig.centre_of(5, 0));
        rig.shot.click(point.0, point.1);
        rig.shot.click(point.0, point.1);
        rig.settle();
        assert_eq!(
            rig.session.selected_text().as_deref(),
            Some("two-three"),
            "{scheme:?} {scale}x: a double click selects the word under it"
        );
        // Three clicks in a row are the line (the settle above was long enough to end the double click).
        rig.shot.click(point.0, point.1);
        rig.shot.click(point.0, point.1);
        rig.shot.click(point.0, point.1);
        rig.settle();
        assert!(
            rig.session
                .selected_text()
                .is_some_and(|text| text.starts_with("one two-three four")),
            "{scheme:?} {scale}x: a triple click selects the line"
        );
    }
}

/// The wheel scrolls the history three lines a notch and the view returns to the bottom on a key.
#[test]
fn the_wheel_scrolls_the_history_and_a_key_returns_to_the_bottom() {
    let script: String = (0..120).map(|line| format!("line {line}\r\n")).collect();
    for (scheme, scale) in LOOKS {
        let mut rig = rig(&script, true, SIZE, scale, scheme);
        let (offset, history) = rig.session.scrolled();
        assert_eq!(
            offset, 0,
            "{scheme:?} {scale}x: the view starts at the bottom"
        );
        assert!(
            history > 50,
            "{scheme:?} {scale}x: the scrolled-off lines are kept"
        );
        let cell = rig.cell();
        let point = rig.at(rig.centre_of(5, 5));
        // A touchpad's pixels: three rows of them move three lines.
        rig.shot.scroll(point.0, point.1, cell.height * 3.0 * scale);
        rig.settle();
        assert_eq!(
            rig.session.scrolled().0,
            3,
            "{scheme:?} {scale}x: three rows of travel scroll three lines"
        );
        rig.show("scrolled");
        rig.click_cell(5, 5);
        rig.type_text("x");
        assert_eq!(
            rig.session.scrolled().0,
            0,
            "{scheme:?} {scale}x: typing puts the view at the bottom"
        );
        // Shift and Page Up scroll a page without the program hearing of it.
        let before = rig.written().len();
        rig.shot
            .key_with(Key::Named(NamedKey::PageUp), Modifiers::SHIFT);
        rig.settle();
        assert!(
            rig.session.scrolled().0 > 10,
            "{scheme:?} {scale}x: a page up"
        );
        assert_eq!(
            rig.written().len(),
            before,
            "{scheme:?} {scale}x: the program is not sent a history key"
        );
    }
}

/// A program that asks for the mouse is sent the press and the release, and Shift keeps the selection for the user.
#[test]
fn a_program_that_asks_for_the_mouse_is_sent_it_and_shift_keeps_the_selection() {
    for (scheme, scale) in LOOKS {
        // 1000: report presses; 1006: in the SGR encoding.
        let mut rig = rig(
            "\x1b[?1000h\x1b[?1006hselect me",
            false,
            SIZE,
            scale,
            scheme,
        );
        assert!(rig.session.program_uses_mouse());
        let point = rig.at(rig.centre_of(2, 0));
        rig.shot.press(point);
        rig.shot.release(point);
        rig.settle();
        assert_eq!(
            String::from_utf8(rig.written()).unwrap(),
            "\x1b[<0;3;1M\x1b[<0;3;1m",
            "{scheme:?} {scale}x: the press and the release are reported, one based"
        );
        assert!(
            rig.session.selected_text().is_none(),
            "{scheme:?} {scale}x: a program with the mouse has no selection made for it"
        );
    }
}

/// The program writes output while the thread that draws is not waiting for it, and none of the session's calls waits for a
/// program that has stopped reading.
#[test]
fn the_program_runs_off_the_calling_thread_and_no_call_waits_for_it() {
    struct Stalled;
    impl TerminalBackend for Stalled {
        fn run(self: Box<Self>, io: BackendIo) {
            io.output.started(None);
            // Never reads its input: a program stopped in the middle of something.
            std::thread::sleep(Duration::from_secs(3));
            drop(io);
        }
    }
    let seen = Arc::new(Mutex::new(Seen::default()));
    let (session, _) = {
        let backend = Loopback {
            script: b"hello".to_vec(),
            echo: false,
            seen: seen.clone(),
        };
        (TerminalSession::with_backend(backend, 80, 24, 100), ())
    };
    wait_for("the program's output", || session.screen_text() == "hello");
    assert_ne!(
        seen.lock().unwrap().ran_on,
        Some(std::thread::current().id()),
        "the backend runs on a thread of its own"
    );
    let stalled = TerminalSession::with_backend(Stalled, 80, 24, 100);
    let began = Instant::now();
    for round in 0..200 {
        stalled.write(b"typing into a program that is not reading\r");
        stalled.resize(80 + (round % 5), 24);
        let _ = stalled.screen_text();
        stalled.scroll(super::keys::Scrolling::Lines(1));
    }
    assert!(
        began.elapsed() < Duration::from_millis(1500),
        "a stalled program held the caller for {:?}",
        began.elapsed()
    );
}

/// A real shell on a real pseudo-terminal: it runs, answers, and its exit is a state the owner can read.
#[test]
fn a_command_runs_on_a_pseudo_terminal_and_its_exit_is_a_state() {
    let session = TerminalSession::spawn(
        TerminalConfig::new("/bin/sh")
            .arguments([
                "-c",
                "stty -echo; printf 'ready\\n'; read line; printf 'got:%s\\n' \"$line\"; exit 3",
            ])
            .directory("/"),
    );
    wait_for("the program to start", || {
        matches!(session.state(), SessionState::Running { pid: Some(_) })
            || session.state().is_over()
    });
    wait_for("its first line", || session.screen_text().contains("ready"));
    session.write(b"hello\r");
    wait_for("its answer", || session.screen_text().contains("got:hello"));
    wait_for("its exit", || session.state().is_over());
    assert_eq!(
        session.state(),
        SessionState::Exited(ExitInfo { code: 3 }),
        "the exit code is the program's"
    );
    // What it printed stays on the screen.
    assert!(session.screen_text().contains("got:hello"));
}

#[test]
fn a_program_that_cannot_start_is_a_failed_state_with_the_reason() {
    let session = TerminalSession::spawn(TerminalConfig::new("/nonexistent/bingux-terminal-test"));
    wait_for("the failure", || session.state().is_over());
    assert!(
        matches!(session.state(), SessionState::Failed(reason) if reason.contains("bingux-terminal-test")),
        "the reason names the program"
    );
}

/// What the program asks the terminal (here, the cursor position) is answered through the same path as typing.
#[test]
fn the_terminal_answers_the_programs_queries() {
    let (session, seen) = loopback("ab\x1b[6n", false);
    wait_for("the answer to reach the program", || {
        seen.lock().unwrap().written == b"\x1b[1;3R"
    });
    drop(session);
}

// ---- A root with no window -----------------------------------------------------

/// The view in an embed root, as a plugin has it: the root lives on a thread of its own and is woken by the host's waker,
/// the program's output arrives from other threads, and keys come in through the root's input.
#[test]
fn the_view_works_in_an_embed_root_on_a_plugin_thread() {
    use crate::embed::{Appearance, EmbedRoot, KeyEvent};
    let wakes = Arc::new(AtomicUsize::new(0));
    let handle = std::thread::spawn({
        let wakes = wakes.clone();
        move || {
            let (session, seen) = loopback("$ ", true);
            let app_session = session.clone();
            let mut root = EmbedRoot::new(
                move || {
                    rect()
                        .width(Size::px(EMBED_SIZE.0))
                        .height(Size::px(EMBED_SIZE.1))
                        .child(terminal(app_session.clone()).label("Terminal"))
                        .into_element()
                },
                EMBED_SIZE,
                1.0,
                Appearance::default(),
            );
            let woken = wakes.clone();
            root.set_waker(move || {
                woken.fetch_add(1, Ordering::SeqCst);
            });
            let mut pixels = vec![0u8; root.pixel_buffer_len()];
            let mut turn = |root: &mut EmbedRoot, pixels: &mut Vec<u8>| {
                std::thread::sleep(Duration::from_millis(30));
                root.tick(Instant::now());
                root.render(pixels)
            };
            // The first frames: the grid is sized and the prompt drawn.
            for _ in 0..10 {
                turn(&mut root, &mut pixels);
            }
            wait_for("the prompt", || session.screen_text() == "$");
            assert!(
                session.size().0 > 20,
                "the root sized the grid to its room: {:?}",
                session.size()
            );
            // A press gives the terminal the keyboard; then keys reach the program through the root.
            root.pointer_move(40.0, 40.0);
            root.pointer_down(40.0, 40.0, crate::embed::PointerButton::Left);
            root.pointer_up(40.0, 40.0, crate::embed::PointerButton::Left);
            for _ in 0..4 {
                turn(&mut root, &mut pixels);
            }
            for text in ["l", "s"] {
                root.key(&KeyEvent::down(text, text));
                root.key(&KeyEvent::up(text));
            }
            let mut damaged = false;
            for _ in 0..10 {
                damaged |= !turn(&mut root, &mut pixels).is_empty();
            }
            wait_for("the program to hear the keys", || {
                seen.lock().unwrap().written == b"ls"
            });
            // The echo wakes the root without anyone polling it, and the next frame has it.
            wait_for("a wake from the echo", || wakes.load(Ordering::SeqCst) > 0);
            for _ in 0..20 {
                damaged |= !turn(&mut root, &mut pixels).is_empty();
            }
            assert!(damaged, "the echo was drawn");
            assert_eq!(session.screen_text(), "$ ls");
            // The program never ran on this thread.
            assert_ne!(
                seen.lock().unwrap().ran_on,
                Some(std::thread::current().id())
            );
            // At rest the root is not woken: the terminal has no timer of its own.
            let before = wakes.load(Ordering::SeqCst);
            for _ in 0..5 {
                turn(&mut root, &mut pixels);
            }
            std::thread::sleep(Duration::from_millis(300));
            assert_eq!(
                wakes.load(Ordering::SeqCst),
                before,
                "an idle terminal wakes nobody"
            );
        }
    });
    handle.join().expect("the embed root thread ran to the end");
}

/// A terminal whose program writes between two bands of one picture is painted from one screen.
///
/// A picture of a large terminal is painted in bands over several frames, and a program writes whenever it likes. Ways this
/// goes wrong, and what the test looks at for each:
/// 1. A band draws the session's live screen: the first band shows the screen as it was, the rest as it is, and the picture
///    is a mixture that no frame of the tree describes. The root compares the finished picture with a whole paint and panics
///    in a test when they differ, so the render call that finishes the picture fails with that message.
/// 2. The paint that checks the picture reads the live screen and the bands the snapshot (or the other way round): the same
///    panic, from the other side.
/// 3. The picture is never finished, because the screen keeps changing under it: the loop of render calls ends without a
///    shown picture, and the test fails on that.
#[test]
fn output_between_two_bands_of_one_picture_is_drawn_from_the_screen_the_frame_was_made_with() {
    use crate::embed::{Appearance, EmbedRoot};
    let size = (400.0, 300.0);
    let (session, _seen) = loopback("$ ", true);
    let app_session = session.clone();
    let mut root = EmbedRoot::new(
        move || {
            rect()
                .width(Size::px(size.0))
                .height(Size::px(size.1))
                .child(terminal(app_session.clone()).label("Terminal"))
                .into_element()
        },
        size,
        1.0,
        Appearance::default(),
    );
    root.set_paint_slice(Some(Duration::ZERO));
    let mut pixels = vec![0u8; root.pixel_buffer_len()];
    let turn = |root: &mut EmbedRoot, pixels: &mut Vec<u8>| {
        std::thread::sleep(Duration::from_millis(20));
        root.tick(Instant::now());
        root.render(pixels)
    };
    // The first picture, and the grid sized to the room.
    for _ in 0..80 {
        turn(&mut root, &mut pixels);
        if !root.painting() && session.screen_text() == "$" {
            break;
        }
    }
    wait_for("the prompt", || session.screen_text() == "$");
    // A picture of all of it again: the whole tree, in bands.
    root.invalidate();
    root.tick(Instant::now());
    assert!(
        root.render(&mut pixels).is_empty() && root.painting(),
        "the first band is painted and the picture is not shown yet"
    );
    // The program writes between the first band and the rest. The root is not ticked, so the tree is the one the first band
    // was painted from.
    session.write(b"hello");
    wait_for("the echo", || session.screen_text().contains("hello"));
    let mut shown = false;
    for _ in 0..40 {
        if !root.render(&mut pixels).is_empty() {
            shown = true;
            break;
        }
    }
    assert!(shown, "the picture was shown whole");
    // The next turns have the new screen in them, and each picture is compared with a whole paint again.
    for _ in 0..40 {
        turn(&mut root, &mut pixels);
    }
    assert!(!root.painting(), "the root settled");
}
