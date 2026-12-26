//! A terminal session: a program on a pseudo-terminal, and the grid its output builds.
//!
//! Nothing here runs on the thread that draws. A session owns four threads and never blocks the caller:
//!
//! | Thread | What it does |
//! | ------ | ------------ |
//! | backend | starts the program, then writes what the view typed to it and resizes it |
//! | reader | reads the program's output, blocking, and hands the bytes on |
//! | waiter | waits for the program to end |
//! | session | parses the bytes into the grid under a lock, and wakes the views |
//!
//! The grid is `rio-vt`'s: a VT parser and a grid with scrollback, which is also what answers the program's queries
//! (device attributes, cursor position), through the same input path as typing. A view locks the grid for the length of a
//! paint or a pointer event; the session thread locks it for at most [`SLICE`] bytes of parsing at a time, so neither
//! waits for long behind the other even while a program floods the terminal.
//!
//! What the program is, is a [`TerminalBackend`]. [`PtyBackend`] runs a command on a pseudo-terminal; anything else that
//! produces bytes and takes keystrokes (a serial line, a remote shell) is another backend.

use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, SyncSender, channel, sync_channel};
use std::sync::{Arc, Mutex, MutexGuard, Weak};

use freya::prelude::Modifiers;
use portable_pty::{CommandBuilder, PtySize, native_pty_system};
use rio_vt::ansi::CursorShape;
use rio_vt::crosswords::grid::Scroll;
use rio_vt::crosswords::pos::{Column, Line, Pos, Side};
use rio_vt::crosswords::{Crosswords, CrosswordsSize, Mode};
use rio_vt::event::{EventListener, RioEvent, WindowId};
use rio_vt::performer::handler::Processor;
use rio_vt::selection::{Selection, SelectionType};

use super::cell::{read_row, word_span};
use super::keys::Scrolling;
use super::mouse::{self, TerminalMouseButton};
use crate::task::Feed;

/// The most bytes parsed under one hold of the grid's lock.
pub const SLICE: usize = 16 * 1024;
/// Chunks of output that may wait for the parser before the reader is made to wait for it, which is how a program that
/// prints faster than the terminal parses is slowed down.
const BACKLOG: usize = 64;
/// How much of the screen the accessibility tree is told, in lines.
const SPOKEN_LINES: usize = 200;

/// How a session starts its program.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalConfig {
    pub program: String,
    pub arguments: Vec<String>,
    /// Where the program starts; the user's home when `None`.
    pub directory: Option<PathBuf>,
    /// Variables set for the program, beside the inherited environment and `TERM`, `COLORTERM`.
    pub environment: Vec<(String, String)>,
    /// How many lines scrolled off the top are kept.
    pub scrollback: usize,
    pub columns: u16,
    pub rows: u16,
}

impl TerminalConfig {
    /// `program` with no arguments, in the home directory.
    pub fn new(program: impl Into<String>) -> Self {
        Self {
            program: program.into(),
            arguments: Vec::new(),
            directory: None,
            environment: Vec::new(),
            scrollback: 1000,
            columns: 80,
            rows: 24,
        }
    }

    /// The user's shell (`$SHELL`, or `/bin/sh`) in the home directory.
    pub fn shell() -> Self {
        let shell = std::env::var("SHELL")
            .ok()
            .filter(|shell| !shell.is_empty())
            .unwrap_or_else(|| "/bin/sh".to_owned());
        Self::new(shell)
    }

    pub fn arguments(mut self, arguments: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.arguments = arguments.into_iter().map(Into::into).collect();
        self
    }

    pub fn directory(mut self, directory: impl Into<PathBuf>) -> Self {
        self.directory = Some(directory.into());
        self
    }

    pub fn environment(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.environment.push((name.into(), value.into()));
        self
    }

    pub fn scrollback(mut self, lines: usize) -> Self {
        self.scrollback = lines;
        self
    }
}

/// How a program ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExitInfo {
    /// The exit code; 128 and the signal number for a program a signal ended.
    pub code: u32,
}

impl ExitInfo {
    pub fn success(self) -> bool {
        self.code == 0
    }
}

/// Where a session is in its life.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SessionState {
    /// The backend has not started the program yet.
    Starting,
    /// The program runs; `pid` is its process id when the backend has one.
    Running { pid: Option<u32> },
    /// The program ended. Its last output stays on the grid.
    Exited(ExitInfo),
    /// The program could not be started.
    Failed(String),
}

impl SessionState {
    /// The program is over, one way or the other.
    pub fn is_over(&self) -> bool {
        matches!(self, Self::Exited(_) | Self::Failed(_))
    }
}

/// What a backend is told.
#[derive(Debug)]
pub enum BackendInput {
    /// What the user typed or pasted, and the program's answers to the terminal's queries.
    Bytes(Vec<u8>),
    /// The grid is now this size.
    Resize { columns: u16, rows: u16 },
    /// The session is gone: stop the program.
    Close,
}

enum Event {
    Bytes(Vec<u8>),
    Started(Option<u32>),
    Exited(ExitInfo),
    Failed(String),
    Close,
}

/// What a backend reports to its session; clones go to whichever of the backend's threads need one.
#[derive(Clone)]
pub struct BackendOutput {
    events: SyncSender<Event>,
}

impl BackendOutput {
    /// Output of the program. Blocks while the parser is far behind. `false` once the session is gone.
    pub fn bytes(&self, data: Vec<u8>) -> bool {
        self.events.send(Event::Bytes(data)).is_ok()
    }

    /// The program started.
    pub fn started(&self, pid: Option<u32>) {
        let _ = self.events.send(Event::Started(pid));
    }

    /// The program ended.
    pub fn exited(&self, info: ExitInfo) {
        let _ = self.events.send(Event::Exited(info));
    }

    /// The program could not be started; `message` says why.
    pub fn failed(&self, message: impl Into<String>) {
        let _ = self.events.send(Event::Failed(message.into()));
    }
}

/// What a backend runs with.
pub struct BackendIo {
    pub output: BackendOutput,
    pub input: Receiver<BackendInput>,
}

/// The program behind a session.
pub trait TerminalBackend: Send + 'static {
    /// Runs the program, on a thread of its own. Output goes to `io.output`; keystrokes arrive on `io.input`. Returns once
    /// `io.input` says [`BackendInput::Close`] (or closes), having stopped the program.
    fn run(self: Box<Self>, io: BackendIo);
}

/// A command on a pseudo-terminal.
pub struct PtyBackend {
    config: TerminalConfig,
}

impl PtyBackend {
    pub fn new(config: TerminalConfig) -> Self {
        Self { config }
    }

    fn start(
        &self,
    ) -> Result<
        (
            Box<dyn portable_pty::MasterPty + Send>,
            Box<dyn portable_pty::Child + Send + Sync>,
        ),
        String,
    > {
        let size = PtySize {
            rows: self.config.rows.max(1),
            cols: self.config.columns.max(1),
            pixel_width: 0,
            pixel_height: 0,
        };
        let pair = native_pty_system()
            .openpty(size)
            .map_err(|error| crate::tr!("ui-terminal-no-pty", error = error.to_string()))?;
        let mut command = CommandBuilder::new(&self.config.program);
        command.args(&self.config.arguments);
        let home = std::env::var_os("HOME").map(PathBuf::from);
        if let Some(directory) = self.config.directory.clone().or(home) {
            command.cwd(directory);
        }
        // What a program tells terminals apart by: the capabilities of the emulation, true colour, and a dark ground.
        if std::env::var_os("TERM").is_none_or(|term| term.is_empty() || term == "dumb") {
            command.env("TERM", "xterm-256color");
        }
        command.env("COLORTERM", "truecolor");
        command.env("COLORFGBG", "15;0");
        for (name, value) in &self.config.environment {
            command.env(name, value);
        }
        let child = pair.slave.spawn_command(command).map_err(|error| {
            crate::tr!(
                "ui-terminal-no-start",
                program = self.config.program.clone(),
                error = error.to_string()
            )
        })?;
        // The master hears the program end only when no copy of the slave is left open.
        drop(pair.slave);
        Ok((pair.master, child))
    }
}

impl TerminalBackend for PtyBackend {
    fn run(self: Box<Self>, io: BackendIo) {
        let BackendIo { output, input } = io;
        let (master, mut child) = match self.start() {
            Ok(started) => started,
            Err(message) => {
                output.failed(message);
                return;
            }
        };
        let (mut reader, mut writer) = match (master.try_clone_reader(), master.take_writer()) {
            (Ok(reader), Ok(writer)) => (reader, writer),
            (Err(error), _) | (_, Err(error)) => {
                let _ = child.kill();
                output.failed(crate::tr!(
                    "ui-terminal-no-channel",
                    error = error.to_string()
                ));
                return;
            }
        };
        output.started(child.process_id());
        let mut killer = child.clone_killer();
        let reads = output.clone();
        std::thread::Builder::new()
            .name("terminal-reader".to_owned())
            .spawn(move || {
                let mut buffer = vec![0u8; 64 * 1024];
                loop {
                    match reader.read(&mut buffer) {
                        Ok(0) | Err(_) => break,
                        Ok(count) => {
                            if !reads.bytes(buffer[..count].to_vec()) {
                                break;
                            }
                        }
                    }
                }
            })
            .ok();
        let waits = output.clone();
        std::thread::Builder::new()
            .name("terminal-waiter".to_owned())
            .spawn(move || {
                let code = child.wait().map_or(1, |status| status.exit_code());
                waits.exited(ExitInfo { code });
            })
            .ok();
        for message in input {
            match message {
                BackendInput::Bytes(data) => {
                    // A write that fails (the program has gone) is the waiter's news to tell, not an error here.
                    if writer
                        .write_all(&data)
                        .and_then(|()| writer.flush())
                        .is_err()
                    {
                        continue;
                    }
                }
                BackendInput::Resize { columns, rows } => {
                    let _ = master.resize(PtySize {
                        rows: rows.max(1),
                        cols: columns.max(1),
                        pixel_width: 0,
                        pixel_height: 0,
                    });
                }
                BackendInput::Close => break,
            }
        }
        let _ = killer.kill();
    }
}

/// What the grid's events do outside the grid.
#[derive(Clone)]
pub(crate) struct Listener {
    input: Sender<BackendInput>,
    title: Arc<Mutex<Option<String>>>,
    clipboard: Arc<Mutex<Option<String>>>,
}

impl EventListener for Listener {
    fn send_event(&self, event: RioEvent, _window: WindowId) {
        match event {
            // The program asked the terminal something (device attributes, the cursor position): the answer goes back the
            // way typing does.
            RioEvent::PtyWrite(_, text) => {
                let _ = self.input.send(BackendInput::Bytes(text.into_bytes()));
            }
            RioEvent::Title(title) => *lock(&self.title) = Some(title),
            RioEvent::ResetTitle => *lock(&self.title) = None,
            RioEvent::ClipboardStore(_, text) => *lock(&self.clipboard) = Some(text),
            _ => {}
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The grid, the parser that feeds it, and the pointer state of the press in progress.
pub(crate) struct Core {
    pub(crate) term: Crosswords<Listener>,
    processor: Processor,
    pressed: Option<TerminalMouseButton>,
    selecting: Option<Anchor>,
    /// The pointer left the cell it pressed on, so the selection is one.
    dragged: bool,
}

/// What a selection in progress grows from.
#[derive(Clone, Copy)]
struct Anchor {
    unit: SelectionUnit,
    /// The first and last cell of the unit pressed on, in grid lines.
    first: Pos,
    last: Pos,
    side: Side,
}

/// How much one step of a drag selects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectionUnit {
    /// A cell: a click and drag.
    Cell,
    /// A word: a double click.
    Word,
    /// A line: a triple click.
    Line,
}

struct Shared {
    core: Mutex<Core>,
    state: Mutex<SessionState>,
    title: Arc<Mutex<Option<String>>>,
    clipboard: Arc<Mutex<Option<String>>>,
    views: Mutex<Vec<Weak<Feed<()>>>>,
    input: Sender<BackendInput>,
}

impl Shared {
    /// Tells every view that something it draws changed.
    fn changed(&self) {
        lock(&self.views).retain(|view| match view.upgrade() {
            Some(feed) => {
                feed.push(());
                true
            }
            None => false,
        });
    }

    fn send(&self, data: Vec<u8>) {
        let _ = self.input.send(BackendInput::Bytes(data));
    }
}

/// Stops the program when the last handle of a session goes.
struct Guard {
    input: Sender<BackendInput>,
    events: SyncSender<Event>,
}

impl Drop for Guard {
    fn drop(&mut self) {
        let _ = self.input.send(BackendInput::Close);
        let _ = self.events.try_send(Event::Close);
    }
}

/// Wakes a view when the session changed. Hold it in a task: `while updates.next().await.is_some() { redraw }`.
pub struct Updates(Arc<Feed<()>>);

impl Updates {
    /// Waits for a change. Changes that came while the caller was busy are one.
    pub async fn next(&self) -> Option<()> {
        let change = self.0.next().await;
        self.0.clear();
        change
    }
}

/// A program on a terminal, drawn by [`terminal`](super::terminal) and driven by its keys.
///
/// A session is a handle: clones share the program, and the program is stopped when the last clone is dropped. Every
/// method returns without waiting for the program.
#[derive(Clone)]
pub struct TerminalSession {
    shared: Arc<Shared>,
    _guard: Arc<Guard>,
}

impl PartialEq for TerminalSession {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.shared, &other.shared)
    }
}

impl TerminalSession {
    /// Starts `config.program` on a pseudo-terminal. Returns at once; [`state`](Self::state) says how it went.
    pub fn spawn(config: TerminalConfig) -> Self {
        let scrollback = config.scrollback;
        let (columns, rows) = (config.columns, config.rows);
        Self::with_backend(PtyBackend::new(config), columns, rows, scrollback)
    }

    /// A session on any backend, with a grid of `columns` by `rows` keeping `scrollback` lines.
    pub fn with_backend(
        backend: impl TerminalBackend,
        columns: u16,
        rows: u16,
        scrollback: usize,
    ) -> Self {
        let (input_sender, input_receiver) = channel();
        let (event_sender, event_receiver) = sync_channel(BACKLOG);
        let title = Arc::new(Mutex::new(None));
        let clipboard = Arc::new(Mutex::new(None));
        let listener = Listener {
            input: input_sender.clone(),
            title: title.clone(),
            clipboard: clipboard.clone(),
        };
        let term = Crosswords::new(
            CrosswordsSize::new(usize::from(columns.max(1)), usize::from(rows.max(1))),
            CursorShape::Block,
            listener,
            WindowId::from(0),
            0,
            scrollback,
        );
        let shared = Arc::new(Shared {
            core: Mutex::new(Core {
                term,
                processor: Processor::default(),
                pressed: None,
                selecting: None,
                dragged: false,
            }),
            state: Mutex::new(SessionState::Starting),
            title,
            clipboard,
            views: Mutex::new(Vec::new()),
            input: input_sender.clone(),
        });
        let io = BackendIo {
            output: BackendOutput {
                events: event_sender.clone(),
            },
            input: input_receiver,
        };
        if let Err(error) = std::thread::Builder::new()
            .name("terminal-backend".to_owned())
            .spawn(move || Box::new(backend).run(io))
        {
            *lock(&shared.state) = SessionState::Failed(crate::tr!(
                "ui-terminal-no-thread-program",
                error = error.to_string()
            ));
        }
        let parser = shared.clone();
        if let Err(error) = std::thread::Builder::new()
            .name("terminal-session".to_owned())
            .spawn(move || parse_loop(&parser, &event_receiver))
        {
            *lock(&shared.state) = SessionState::Failed(crate::tr!(
                "ui-terminal-no-thread-session",
                error = error.to_string()
            ));
        }
        Self {
            shared,
            _guard: Arc::new(Guard {
                input: input_sender,
                events: event_sender,
            }),
        }
    }

    /// Where the program is in its life.
    pub fn state(&self) -> SessionState {
        lock(&self.shared.state).clone()
    }

    /// The title the program set (`OSC 0` and `OSC 2`).
    pub fn title(&self) -> Option<String> {
        lock(&self.shared.title).clone()
    }

    /// What the program last stored on the clipboard (`OSC 52`), if it did.
    pub fn clipboard_request(&self) -> Option<String> {
        lock(&self.shared.clipboard).take()
    }

    /// A feed that says when to draw again: the grid changed, or the state did.
    pub fn updates(&self) -> Updates {
        let feed = Arc::new(Feed::<()>::default());
        lock(&self.shared.views).push(Arc::downgrade(&feed));
        // A view that arrives late draws what is there.
        feed.push(());
        Updates(feed)
    }

    pub(crate) fn core(&self) -> MutexGuard<'_, Core> {
        lock(&self.shared.core)
    }

    /// The grid's size in cells, as `(columns, rows)`.
    pub fn size(&self) -> (u16, u16) {
        let core = self.core();
        (
            core.term.columns().min(usize::from(u16::MAX)) as u16,
            core.term.screen_lines().min(usize::from(u16::MAX)) as u16,
        )
    }

    /// Resizes the grid and the program's terminal. Text reflows with the width; the scrollback is kept.
    pub fn resize(&self, columns: u16, rows: u16) {
        let (columns, rows) = (columns.max(1), rows.max(1));
        {
            let mut core = self.core();
            if core.term.columns() == usize::from(columns)
                && core.term.screen_lines() == usize::from(rows)
            {
                return;
            }
            core.term
                .resize(CrosswordsSize::new(usize::from(columns), usize::from(rows)));
        }
        let _ = self
            .shared
            .input
            .send(BackendInput::Resize { columns, rows });
        self.shared.changed();
    }

    /// Typed input for the program: it also puts the view at the bottom and drops the selection, as typing does.
    pub fn write(&self, data: &[u8]) {
        {
            let mut core = self.core();
            core.term.selection = None;
            core.selecting = None;
            core.term.scroll_display(Scroll::Bottom);
        }
        self.shared.send(data.to_vec());
        self.shared.changed();
    }

    /// Pastes `text`: between the bracketed-paste markers when the program asked for them, with line ends as the Return key
    /// sends them when it did not.
    pub fn paste(&self, text: &str) {
        let bracketed = self.core().term.mode().contains(Mode::BRACKETED_PASTE);
        let mut data = Vec::with_capacity(text.len() + 12);
        if bracketed {
            data.extend_from_slice(b"\x1b[200~");
            data.extend(text.replace(['\x1b', '\x03'], "").bytes());
            data.extend_from_slice(b"\x1b[201~");
        } else {
            data.extend(text.replace("\r\n", "\r").replace('\n', "\r").bytes());
        }
        self.write(&data);
    }

    /// The window around the terminal gained or lost the keyboard: a program that asked for it (mode 1004) is told.
    pub fn focus_changed(&self, focused: bool) {
        if self.core().term.mode().contains(Mode::FOCUS_IN_OUT) {
            self.shared.send(if focused {
                b"\x1b[I".to_vec()
            } else {
                b"\x1b[O".to_vec()
            });
        }
    }

    /// The program's terminal modes, for the view's rules about keys and the mouse.
    pub(crate) fn mode(&self) -> Mode {
        self.core().term.mode()
    }

    /// Scrolls the history. The alternate screen has none.
    pub(crate) fn scroll(&self, by: Scrolling) {
        {
            let mut core = self.core();
            if core.term.mode().contains(Mode::ALT_SCREEN) {
                return;
            }
            let rows = core.term.screen_lines() as i32;
            core.term.scroll_display(match by {
                Scrolling::Lines(lines) => Scroll::Delta(lines),
                Scrolling::Pages(pages) => Scroll::Delta(pages * (rows - 1).max(1)),
                Scrolling::Top => Scroll::Top,
                Scrolling::Bottom => Scroll::Bottom,
            });
        }
        self.shared.changed();
    }

    /// How far the view is scrolled back, and how many lines of history there are.
    pub fn scrolled(&self) -> (usize, usize) {
        let core = self.core();
        (core.term.display_offset(), core.term.history_size())
    }

    /// Whether the program has asked for the mouse; a press then goes to it and not to the selection, unless Shift is held.
    pub fn program_uses_mouse(&self) -> bool {
        self.mode().intersects(Mode::MOUSE_MODE)
    }

    // ----- the mouse

    /// A press at a cell (`row` and `column` of the view; `side` is the half of the cell). `unit` is what a drag selects.
    pub(crate) fn mouse_down(
        &self,
        row: usize,
        column: usize,
        side: Side,
        button: TerminalMouseButton,
        unit: SelectionUnit,
        modifiers: Modifiers,
    ) {
        let mut core = self.core();
        core.pressed = Some(button);
        let mode = core.term.mode();
        if !modifiers.contains(Modifiers::SHIFT) && mode.intersects(Mode::MOUSE_MODE) {
            drop(core);
            self.shared
                .send(mouse::press(row, column, button, mode, modifiers));
            return;
        }
        if button != TerminalMouseButton::Left {
            return;
        }
        let (row, column) = clamp_cell(&core, row, column);
        let line = Line(row as i32 - core.term.display_offset() as i32);
        let at = Pos::new(line, Column(column));
        let anchor = match unit {
            SelectionUnit::Cell => Anchor {
                unit,
                first: at,
                last: at,
                side,
            },
            SelectionUnit::Word => {
                let mut cells = Vec::new();
                read_row(&core.term, row, &mut cells);
                let (first, last) = word_span(&cells, column);
                Anchor {
                    unit,
                    first: Pos::new(line, Column(first)),
                    last: Pos::new(line, Column(last)),
                    side,
                }
            }
            SelectionUnit::Line => Anchor {
                unit,
                first: at,
                last: at,
                side,
            },
        };
        core.selecting = Some(anchor);
        core.dragged = false;
        core.term.selection = Some(match unit {
            // A click alone selects nothing: the selection starts to exist when the pointer moves to another cell.
            SelectionUnit::Cell => Selection::new(SelectionType::Simple, at, side),
            SelectionUnit::Word => {
                let mut selection = Selection::new(SelectionType::Simple, anchor.first, Side::Left);
                selection.update(anchor.last, Side::Right);
                selection
            }
            SelectionUnit::Line => Selection::new(SelectionType::Lines, at, side),
        });
        drop(core);
        self.shared.changed();
    }

    /// The pointer moved to a cell with a button held (or not: a program that wants every motion hears of it).
    pub(crate) fn mouse_move(&self, row: usize, column: usize, side: Side, modifiers: Modifiers) {
        let mut core = self.core();
        let held = core.pressed;
        let mode = core.term.mode();
        let shift = modifiers.contains(Modifiers::SHIFT);
        if !shift && mode.intersects(Mode::MOUSE_MODE) {
            let report = if mode.contains(Mode::MOUSE_MOTION) {
                Some(mouse::motion(row, column, held, mode, modifiers))
            } else if mode.contains(Mode::MOUSE_DRAG) && held.is_some() {
                Some(mouse::motion(row, column, held, mode, modifiers))
            } else {
                None
            };
            drop(core);
            if let Some(report) = report {
                self.shared.send(report);
            }
            return;
        }
        if held != Some(TerminalMouseButton::Left) {
            return;
        }
        let Some(anchor) = core.selecting else { return };
        let (row, column) = clamp_cell(&core, row, column);
        let line = Line(row as i32 - core.term.display_offset() as i32);
        let at = Pos::new(line, Column(column));
        if at != anchor.first || side != anchor.side {
            core.dragged = true;
        }
        let selection = match anchor.unit {
            SelectionUnit::Cell => {
                let mut selection =
                    Selection::new(SelectionType::Simple, anchor.first, anchor.side);
                selection.update(at, side);
                selection
            }
            SelectionUnit::Word => {
                let mut cells = Vec::new();
                read_row(&core.term, row, &mut cells);
                let (first, last) = word_span(&cells, column);
                let mut selection;
                if at < anchor.first {
                    selection = Selection::new(SelectionType::Simple, anchor.last, Side::Right);
                    selection.update(Pos::new(line, Column(first)), Side::Left);
                } else {
                    selection = Selection::new(SelectionType::Simple, anchor.first, Side::Left);
                    selection.update(Pos::new(line, Column(last)), Side::Right);
                }
                selection
            }
            SelectionUnit::Line => {
                let mut selection = Selection::new(SelectionType::Lines, anchor.first, anchor.side);
                selection.update(at, side);
                selection
            }
        };
        core.term.selection = Some(selection);
        drop(core);
        self.shared.changed();
    }

    /// A button was released at a cell.
    pub(crate) fn mouse_up(
        &self,
        row: usize,
        column: usize,
        button: TerminalMouseButton,
        modifiers: Modifiers,
    ) {
        let mut core = self.core();
        core.pressed = None;
        let mode = core.term.mode();
        let had_anchor = core.selecting.take();
        if !modifiers.contains(Modifiers::SHIFT) && mode.intersects(Mode::MOUSE_MODE) {
            drop(core);
            self.shared
                .send(mouse::release(row, column, button, mode, modifiers));
            return;
        }
        // A click that never left its cell selected nothing.
        if let Some(anchor) = had_anchor
            && anchor.unit == SelectionUnit::Cell
            && !core.dragged
        {
            core.term.selection = None;
            drop(core);
            self.shared.changed();
        }
    }

    /// A wheel turn over a cell; `lines` is positive going up. Scrolls the history; the alternate screen turns it into the
    /// arrow keys, and a program that has the mouse is told of the notches.
    pub(crate) fn wheel(&self, lines: i32, row: usize, column: usize, modifiers: Modifiers) {
        if lines == 0 {
            return;
        }
        let up = lines > 0;
        let count = lines.unsigned_abs().min(10) as i32;
        let mut core = self.core();
        let mode = core.term.mode();
        if core.term.display_offset() > 0 {
            core.term
                .scroll_display(Scroll::Delta(lines.clamp(-10, 10)));
            drop(core);
            self.shared.changed();
        } else if mode.intersects(Mode::MOUSE_MODE) && !modifiers.contains(Modifiers::SHIFT) {
            drop(core);
            for _ in 0..count {
                self.shared
                    .send(mouse::wheel(row, column, up, mode, modifiers));
            }
        } else if mode.contains(Mode::ALT_SCREEN) {
            drop(core);
            let key: &[u8] = match (up, mode.contains(Mode::APP_CURSOR)) {
                (true, true) => b"\x1bOA",
                (true, false) => b"\x1b[A",
                (false, true) => b"\x1bOB",
                (false, false) => b"\x1b[B",
            };
            for _ in 0..count {
                self.shared.send(key.to_vec());
            }
        } else {
            core.term
                .scroll_display(Scroll::Delta(lines.clamp(-10, 10)));
            drop(core);
            self.shared.changed();
        }
    }

    // ----- the selection and the screen

    /// The selected text.
    pub fn selected_text(&self) -> Option<String> {
        self.core()
            .term
            .selection_to_string()
            .filter(|text| !text.is_empty())
    }

    /// Drops the selection.
    pub fn clear_selection(&self) {
        {
            let mut core = self.core();
            core.term.selection = None;
            core.selecting = None;
        }
        self.shared.changed();
    }

    /// Selects the whole screen and the history.
    pub fn select_all(&self) {
        {
            let mut core = self.core();
            let top = Line(-(core.term.history_size() as i32));
            let bottom = Line(core.term.screen_lines() as i32 - 1);
            let last = Column(core.term.columns().saturating_sub(1));
            let mut selection =
                Selection::new(SelectionType::Simple, Pos::new(top, Column(0)), Side::Left);
            selection.update(Pos::new(bottom, last), Side::Right);
            core.term.selection = Some(selection);
        }
        self.shared.changed();
    }

    /// The text of the screen as the view shows it, a line to a row with the trailing blanks cut: what a screen reader is
    /// given, and what a test reads.
    pub fn screen_text(&self) -> String {
        let core = self.core();
        let mut cells = Vec::new();
        let rows = core.term.screen_lines();
        let first = rows.saturating_sub(SPOKEN_LINES);
        let mut text = String::new();
        for row in first..rows {
            read_row(&core.term, row, &mut cells);
            let line: String = cells
                .iter()
                .filter(|cell| !cell.spacer)
                .map(super::cell::Cell::shown)
                .collect();
            text.push_str(line.trim_end());
            text.push('\n');
        }
        text.truncate(text.trim_end().len());
        text
    }
}

fn clamp_cell(core: &Core, row: usize, column: usize) -> (usize, usize) {
    (
        row.min(core.term.screen_lines().saturating_sub(1)),
        column.min(core.term.columns().saturating_sub(1)),
    )
}

/// The session thread: events from the backend, parsed in turn.
fn parse_loop(shared: &Arc<Shared>, events: &Receiver<Event>) {
    loop {
        // A program that began a synchronized update has a deadline to end it by.
        let deadline = lock(&shared.core).processor.sync_timeout().sync_timeout();
        let event = match deadline {
            Some(at) => {
                match events.recv_timeout(at.saturating_duration_since(crate::clock::real_now())) {
                    Ok(event) => event,
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                        {
                            let mut core = lock(&shared.core);
                            let Core {
                                term, processor, ..
                            } = &mut *core;
                            processor.stop_sync(term);
                        }
                        shared.changed();
                        continue;
                    }
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
                }
            }
            None => match events.recv() {
                Ok(event) => event,
                Err(_) => return,
            },
        };
        match event {
            Event::Bytes(data) => {
                for slice in data.chunks(SLICE) {
                    let mut core = lock(&shared.core);
                    let Core {
                        term, processor, ..
                    } = &mut *core;
                    processor.advance(term, slice);
                }
                shared.changed();
            }
            Event::Started(pid) => {
                *lock(&shared.state) = SessionState::Running { pid };
                shared.changed();
            }
            Event::Exited(info) => {
                *lock(&shared.state) = SessionState::Exited(info);
                shared.changed();
            }
            Event::Failed(message) => {
                *lock(&shared.state) = SessionState::Failed(message);
                shared.changed();
            }
            Event::Close => return,
        }
    }
}
