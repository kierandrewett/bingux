//! The editing surface: the blocks of the note drawn as proportional text, the caret and selection, the keys and the pointer,
//! the slash menu and the context menu.
//!
//! Each block is a text paragraph laid out by the text engine, which also draws its caret and its selection; the view keeps
//! the paragraphs' holders to turn a pointer position into a character and a character into a rectangle. It scrolls by
//! itself (a wheel moves the content, and the caret is kept in view), so every position it reasons about is in the window's
//! logical pixels, as the layout reports them.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use freya::engine::prelude::SkRect;
use freya::prelude::*;
use freya_core::elements::paragraph::ParagraphCursorExt;

use super::commands::{self, HEADING_ROWS, MENU_ROWS, MenuAction, MenuRow, SlashCommand};
use super::handle::{Placed, RichEditorHandle, chars_at_utf16, utf16_at_chars};
use super::model::{Block, Kind, Mark, Pos, Selection, Style};
use crate::component::ComponentName;
use crate::desktop::{popup_card, symbolic_icon};
use crate::input::held_modifiers;
use crate::style::desktop::{DESK_CAPTION, DESK_SMALL, DESK_TEXT};
use crate::style::*;
use crate::surface::use_tokens;
use crate::typography::{Ink, mono_family};

/// The text size of the note.
const TEXT: f32 = 16.0;
/// A heading's size as a multiple of the text, levels 1 to 6.
const HEADING_SCALE: [f32; 6] = [2.0, 1.5, 1.17, 1.0, 0.83, 0.67];
/// Padding round the text: left and right, top and bottom.
const PAD_X: f32 = 12.0;
const PAD_Y: f32 = 16.0;
/// Room under the view where the syntax hint lives.
const BOTTOM: f32 = 24.0;
/// The space between two blocks, and a heading's extra above it.
const GAP: f32 = 8.0;
/// How far each level of a list indents its text, and the width a marker has to the left of it.
const INDENT: f32 = 24.0;
const MARKER: f32 = 20.0;
/// The caret blinks on this cycle.
const BLINK_WAIT: Duration = Duration::from_millis(600);
const BLINK_HALF: Duration = Duration::from_millis(530);
const MULTI_CLICK: Duration = Duration::from_millis(400);
const MULTI_CLICK_SLOP: f64 = 5.0;

// The slash menu (`NotesSlashMenu.qml`).
const SLASH_WIDTH: f32 = 308.0;
const SLASH_ROW: f32 = 48.0;
const SLASH_CHROME: f32 = 66.0;
const SLASH_MAX: f32 = 330.0;
// The context menu (`NotesContextMenu.qml`).
const MENU_WIDTH: f32 = 236.0;
const MENU_ROW: f32 = 28.0;
const MENU_DIVIDER: f32 = 9.0;
const MENU_PAD: f32 = 6.0;

/// The slash menu while it is open.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Slash {
    block: usize,
    /// Where the slash is in its block, in characters.
    start: usize,
    query: String,
    selected: usize,
}

/// The context menu while it is open.
#[derive(Clone, Copy, Debug, PartialEq)]
struct ContextMenu {
    /// Where it was asked for, in the view's coordinates.
    at: (f32, f32),
    headings: bool,
    /// The row the keyboard or the pointer is on.
    current: Option<usize>,
}

/// The note as an editor. Build it with [`rich_editor`].
pub fn rich_editor(handle: RichEditorHandle) -> RichEditorView {
    RichEditorView {
        handle,
        placeholder: String::new(),
        label: String::new(),
        a11y_id: None,
        read_only: false,
        on_change: None,
        on_link: None,
        on_focus_change: None,
    }
}

/// See [`rich_editor`].
#[derive(Clone, PartialEq)]
pub struct RichEditorView {
    handle: RichEditorHandle,
    placeholder: String,
    label: String,
    a11y_id: Option<AccessibilityId>,
    read_only: bool,
    on_change: Option<EventHandler<String>>,
    on_link: Option<EventHandler<String>>,
    on_focus_change: Option<EventHandler<bool>>,
}

impl RichEditorView {
    /// What the empty note says.
    pub fn placeholder(mut self, text: impl Into<String>) -> Self {
        self.placeholder = text.into();
        self
    }

    /// The editor's name for a screen reader.
    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.label = label.into();
        self
    }

    pub fn a11y_id(mut self, id: AccessibilityId) -> Self {
        self.a11y_id = Some(id);
        self
    }

    /// The note can be selected and copied, not changed: a preview.
    pub fn read_only(mut self, read_only: bool) -> Self {
        self.read_only = read_only;
        self
    }

    /// Called with the note as Markdown after every edit. An owner that saves waits a moment before it does.
    pub fn on_change(mut self, handler: impl Into<EventHandler<String>>) -> Self {
        self.on_change = Some(handler.into());
        self
    }

    /// Called with a link's address when it is pressed with Ctrl held.
    pub fn on_link(mut self, handler: impl Into<EventHandler<String>>) -> Self {
        self.on_link = Some(handler.into());
        self
    }

    /// Told when the editor gains or loses the keyboard.
    pub fn on_focus_change(mut self, handler: impl Into<EventHandler<bool>>) -> Self {
        self.on_focus_change = Some(handler.into());
        self
    }
}

/// How a press continues the ones before it.
#[derive(Default)]
struct Presses {
    last: Option<(Instant, (f64, f64), u8)>,
    drag: Option<Drag>,
}

#[derive(Clone, Copy)]
enum Drag {
    Char,
    /// A drag that started on a word: the selection grows by words from it.
    Word {
        first: Pos,
        last: Pos,
    },
    Block {
        block: usize,
    },
}

/// The block under a point of the window, and where in it: the nearest block when the point is between them.
fn block_at(placed: &[Placed], y: f32) -> Option<usize> {
    let mut best: Option<(usize, f32)> = None;
    for (index, place) in placed.iter().enumerate() {
        if place.height <= 0.0 {
            continue;
        }
        let distance = if y < place.y {
            place.y - y
        } else if y > place.y + place.height {
            y - place.y - place.height
        } else {
            0.0
        };
        if best.is_none_or(|(_, nearest)| distance < nearest) {
            best = Some((index, distance));
        }
    }
    best.map(|(index, _)| index)
}

/// The text of the block as the paragraph holds it.
fn paragraph_text(block: &Block) -> String {
    block.text()
}

fn heading_size(level: u8) -> f32 {
    TEXT * HEADING_SCALE[usize::from(level.clamp(1, 6)) - 1]
}

fn block_size(kind: Kind) -> f32 {
    match kind {
        Kind::Heading(level) => heading_size(level),
        Kind::Code => TEXT * 0.9,
        _ => TEXT,
    }
}

/// A run as a span: the note's size and colour, then what its style changes.
fn span_of(
    tokens: &crate::theme::Tokens,
    kind: Kind,
    text: String,
    style: &Style,
) -> Span<'static> {
    let size = block_size(kind);
    let mut span = Span::new(text)
        .font_size(size)
        .color(DeskPaint::Text.color(tokens));
    if style.code || kind == Kind::Code {
        span = span.font_family(mono_family());
    }
    if style.bold || matches!(kind, Kind::Heading(_)) {
        span = span.font_weight(FontWeight::BOLD);
    }
    if style.italic {
        span = span.font_slant(FontSlant::Italic);
    }
    if style.strike {
        span = span.text_decoration(TextDecoration::LineThrough);
    }
    if style.link.is_some() {
        span = span
            .color(DeskPaint::Accent.color(tokens))
            .text_decoration(TextDecoration::Underline);
    }
    span
}

/// A list item: the marker in its column, then the paragraph.
fn marker_row(content: Element, depth: u8, paragraph: Paragraph) -> Element {
    rect()
        .horizontal()
        .width(Size::fill())
        .child(
            rect()
                .width(Size::px(f32::from(depth) * INDENT + MARKER))
                .cross_align(Alignment::End)
                .child(content),
        )
        .child(paragraph)
        .into_element()
}

/// What the view needs of the editor each frame, copied out of the handle so the frame does not hold it.
struct Frame {
    blocks: Vec<Block>,
    selection: Selection,
    numbers: Vec<usize>,
}

impl Component for RichEditorView {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let own_id = use_a11y();
        let a11y = self.a11y_id.unwrap_or(own_id);
        let focus = use_focus(a11y);
        let focused = focus().is_focused();
        let version = self.handle.version;
        let _ = *version.read();
        let mut lit = use_state(|| true);
        let mut slash = use_state::<Option<Slash>>(|| None);
        let mut context = use_state::<Option<ContextMenu>>(|| None);
        let mut layout_changed = use_state(|| 0u64);
        let presses = use_hook(|| Rc::new(RefCell::new(Presses::default())));
        let wheel_travel = use_hook(|| Rc::new(std::cell::Cell::new(0.0f64)));
        let scale = *Platform::get().current_window().scale_factor.read() as f32;
        let _ = *layout_changed.read();

        let mut was_focused = use_state(|| false);
        if *was_focused.peek() != focused {
            was_focused.set(focused);
            if let Some(handler) = &self.on_focus_change {
                handler.call(focused);
            }
            if !focused {
                self.handle.state().editor.seal();
                slash.set(None);
            }
        }
        self.handle.state().on_change = self.on_change.clone();

        // The caret blinks while the editor has the keyboard; a move or a key keeps it lit for a moment.
        let moved = self.handle.state().moved_at;
        let reduced = tokens.reduced_motion;
        use_side_effect_with_deps(&(moved, focused), move |(moved, focused)| {
            lit.set(true);
            if !*focused || reduced {
                return;
            }
            let moved = *moved;
            spawn(async move {
                timer(BLINK_WAIT).await;
                loop {
                    timer(BLINK_HALF).await;
                    if *lit.peek() && Instant::now().duration_since(moved) < BLINK_WAIT {
                        continue;
                    }
                    let next = !*lit.peek();
                    lit.set(next);
                }
            });
        });

        let frame = {
            let inner = self.handle.state();
            let document = inner.editor.document();
            Frame {
                blocks: document.blocks.clone(),
                selection: inner.editor.selection(),
                numbers: (0..document.blocks.len())
                    .map(|index| document.number_of(index))
                    .collect(),
            }
        };
        {
            let mut inner = self.handle.state();
            inner
                .holders
                .resize_with(frame.blocks.len(), ParagraphHolder::default);
            inner.holders.truncate(frame.blocks.len());
            let blank = Placed::default();
            inner.placed.resize(frame.blocks.len(), blank);
        }

        let caret_visible = focused && *lit.read() && !self.read_only;
        let show_caret = caret_visible || (focused && !frame.selection.is_empty());
        let scroll = self.handle.state().scroll;
        let mut content: Vec<Element> = Vec::with_capacity(frame.blocks.len());
        let mut index = 0;
        while index < frame.blocks.len() {
            if let Kind::Cell { table, .. } = frame.blocks[index].kind {
                let mut end = index;
                while end < frame.blocks.len()
                    && matches!(frame.blocks[end].kind, Kind::Cell { table: other, .. } if other == table)
                {
                    end += 1;
                }
                content.push(self.table(&tokens, &frame, index..end, show_caret, layout_changed));
                index = end;
                continue;
            }
            content.push(self.block(&tokens, &frame, index, show_caret, a11y, layout_changed));
            index += 1;
        }

        let empty = frame.blocks.len() == 1
            && frame.blocks[0].is_empty()
            && frame.blocks[0].kind == Kind::Paragraph;
        let hint = active_syntax(&frame);
        let handle = self.handle.clone();
        let read_only = self.read_only;
        let on_link = self.on_link.clone();

        // ---- keys
        let key_handle = handle.clone();
        let on_key_down = move |event: Event<KeyboardEventData>| {
            if !a11y.is_focused() {
                return;
            }
            let today = jiff::Zoned::now().date().to_string();
            let handled = on_key(
                &key_handle,
                &event.key,
                event.modifiers,
                read_only,
                &today,
                &mut slash,
                &mut context,
                scale,
            );
            if handled {
                event.stop_propagation();
                event.prevent_default();
            }
        };

        // ---- pointer
        let down_handle = handle.clone();
        let down_presses = presses.clone();
        let down_link = on_link.clone();
        let on_pointer_down = move |event: Event<PointerEventData>| {
            a11y.request_focus();
            let global = event.global_location();
            let button = event.button();
            let (gx, gy) = (global.x as f32, global.y as f32);
            if context.peek().is_some() {
                context.set(None);
            }
            slash.set(None);
            if button == Some(MouseButton::Right) {
                if !down_handle.peek().selection().is_empty()
                    && pos_in_selection(&down_handle, gx, gy, scale)
                {
                } else if let Some(at) = pos_at(&down_handle, gx, gy, scale) {
                    down_handle.update(|editor| editor.move_to(at, false));
                }
                let origin = down_handle.state().viewport;
                context.set(Some(ContextMenu {
                    at: (gx - origin.x, gy - origin.y),
                    headings: false,
                    current: None,
                }));
                event.stop_propagation();
                return;
            }
            if button == Some(MouseButton::Middle) {
                return;
            }
            // A task's box is a button.
            if let Some(block) = task_box_at(&down_handle, gx, gy) {
                if !read_only {
                    down_handle.update(|editor| editor.toggle_task(block));
                }
                event.stop_propagation();
                return;
            }
            let Some(at) = pos_at(&down_handle, gx, gy, scale) else {
                return;
            };
            let modifiers = held_modifiers();
            if modifiers.contains(Modifiers::CONTROL)
                && let Some(address) = link_at(&down_handle, at)
                && let Some(open) = &down_link
            {
                open.call(address);
                event.stop_propagation();
                return;
            }
            let mut state = down_presses.borrow_mut();
            let now = Instant::now();
            let count = match state.last {
                Some((when, (x, y), count))
                    if now.duration_since(when) < MULTI_CLICK
                        && (x - global.x).abs() < MULTI_CLICK_SLOP
                        && (y - global.y).abs() < MULTI_CLICK_SLOP =>
                {
                    count % 3 + 1
                }
                _ => 1,
            };
            state.last = Some((now, (global.x, global.y), count));
            down_handle.state().goal_x = None;
            state.drag = Some(match count {
                2 => {
                    down_handle.update(|editor| editor.select_word(at));
                    let selection = down_handle.peek().selection();
                    Drag::Word {
                        first: selection.start(),
                        last: selection.end(),
                    }
                }
                3 => {
                    down_handle.update(|editor| editor.select_block(at));
                    Drag::Block { block: at.block }
                }
                _ => {
                    let extend = modifiers.contains(Modifiers::SHIFT);
                    down_handle.update(|editor| editor.move_to(at, extend));
                    Drag::Char
                }
            });
            event.stop_propagation();
        };

        let move_handle = handle.clone();
        let move_presses = presses.clone();
        let on_global_pointer_move = move |event: Event<PointerEventData>| {
            let Some(drag) = move_presses.borrow().drag else {
                return;
            };
            let global = event.global_location();
            let viewport = move_handle.state().viewport;
            let (gx, gy) = (global.x as f32, global.y as f32);
            // Past the top or bottom the view scrolls toward the pointer.
            let overshoot = if gy < viewport.y {
                gy - viewport.y
            } else if gy > viewport.y + viewport.height {
                gy - viewport.y - viewport.height
            } else {
                0.0
            };
            if overshoot != 0.0 {
                scroll_by(&move_handle, overshoot / 2.0);
            }
            let Some(at) = pos_at(
                &move_handle,
                gx,
                gy.clamp(viewport.y, viewport.y + viewport.height),
                scale,
            ) else {
                return;
            };
            move_handle.update(|editor| {
                let anchor = editor.selection().anchor;
                match drag {
                    Drag::Char => editor.move_to(at, true),
                    Drag::Word { first, last } => {
                        let (from, to) = (first, last);
                        let block = &editor.document().blocks[at.block];
                        let (start, end) = block.word_at(at.offset);
                        if at < from {
                            editor.set_selection(Selection {
                                anchor: to,
                                head: Pos::new(at.block, start),
                            });
                        } else {
                            editor.set_selection(Selection {
                                anchor: from,
                                head: Pos::new(
                                    at.block,
                                    end.max(to.offset * usize::from(at.block == to.block)),
                                ),
                            });
                        }
                    }
                    Drag::Block { block } => {
                        let first = block.min(at.block);
                        let last = block.max(at.block);
                        let length = editor.document().blocks[last].len();
                        let _ = anchor;
                        if at.block < block {
                            let end = editor.document().blocks[block].len();
                            editor.set_selection(Selection {
                                anchor: Pos::new(block, end),
                                head: Pos::new(first, 0),
                            });
                        } else {
                            editor.set_selection(Selection {
                                anchor: Pos::new(first, 0),
                                head: Pos::new(last, length),
                            });
                        }
                    }
                }
            });
        };

        let up_presses = presses.clone();
        let on_global_pointer_up = move |_: Event<PointerEventData>| {
            up_presses.borrow_mut().drag = None;
        };

        let wheel_handle = handle.clone();
        let on_wheel = move |event: Event<WheelEventData>| {
            if event.phase.is_end() {
                return;
            }
            let travel = wheel_travel.get() + event.delta_y;
            wheel_travel.set(0.0);
            scroll_by(&wheel_handle, -travel as f32);
            event.stop_propagation();
        };

        // ---- the pieces drawn over the text
        let viewport = self.handle.state().viewport;
        let slash_menu = slash
            .read()
            .clone()
            .map(|state| self.slash_menu(&tokens, &state, a11y, viewport, scale, slash));
        let context_menu = context
            .read()
            .as_ref()
            .copied()
            .map(|state| self.context_menu(&tokens, state, a11y, viewport, context));
        let placeholder = (empty && !self.placeholder.is_empty()).then(|| {
            rect()
                .position(Position::new_absolute().left(PAD_X).top(PAD_Y))
                .child(DESK_TEXT.in_ink(Ink::Desk(DeskPaint::Muted)).label_scaled(
                    &tokens,
                    self.placeholder.clone(),
                    TEXT / 14.0,
                ))
        });
        let syntax = (!hint.is_empty()).then(|| {
            let small = hint.chars().count() > 4;
            rect()
                .position(Position::new_absolute().right(6.0).bottom(6.0))
                .opacity(if focused { 0.65 } else { 0.0 })
                .child(
                    DESK_CAPTION
                        .label_scaled(&tokens, hint.clone(), if small { 9.0 / 12.0 } else { 1.0 })
                        .max_lines(1),
                )
        });
        let spoken = self.handle.peek().plain_text();
        let content_column = rect()
            .position(Position::new_absolute().left(0.0).top(-scroll))
            .width(Size::fill())
            .on_sized({
                let handle = handle.clone();
                move |event: Event<SizedEventData>| {
                    let height = event.area.height();
                    let mut inner = handle.state();
                    if (inner.content_height - height).abs() > 0.5 {
                        inner.content_height = height;
                        drop(inner);
                        bump(&mut layout_changed);
                    }
                }
            })
            .padding((PAD_Y, PAD_X, PAD_Y, PAD_X))
            .vertical()
            .spacing(GAP)
            .children(content);

        let sized_handle = handle.clone();
        rect()
            .component("RichEditor")
            .width(Size::fill())
            .height(Size::fill())
            .overflow(Overflow::Clip)
            .a11y_id(a11y)
            .a11y_focusable(true)
            .a11y_role(AccessibilityRole::MultilineTextInput)
            .a11y_alt(self.label.clone())
            .a11y_builder(move |node| node.set_value(spoken.clone()))
            .cursor(CursorIcon::Text)
            .on_sized(move |event: Event<SizedEventData>| {
                let next = Placed {
                    x: event.area.min_x(),
                    y: event.area.min_y(),
                    width: event.area.width(),
                    height: event.area.height(),
                };
                let mut inner = sized_handle.state();
                if inner.viewport != next {
                    inner.viewport = next;
                    drop(inner);
                    bump(&mut layout_changed);
                }
            })
            .on_key_down(on_key_down)
            .on_pointer_down(on_pointer_down)
            .on_global_pointer_move(on_global_pointer_move)
            .on_global_pointer_up(on_global_pointer_up)
            .on_wheel(on_wheel)
            .child(content_column)
            .maybe_child(placeholder)
            .maybe_child(syntax)
            .maybe_child(slash_menu)
            .maybe_child(context_menu)
            .child(follow_caret(self.handle.clone(), layout_changed, BOTTOM))
    }
}

/// The Markdown marker of the block the caret is in: `#` to `######`, `>`, `-`, `1.`, ` ``` `.
fn active_syntax(frame: &Frame) -> String {
    let block = &frame.blocks[frame.selection.head.block.min(frame.blocks.len() - 1)];
    match block.kind {
        Kind::Heading(level) => "#".repeat(usize::from(level)),
        Kind::Quote => ">".to_owned(),
        Kind::Bullet(_) | Kind::Task { .. } => "-".to_owned(),
        Kind::Numbered(_) => "1.".to_owned(),
        Kind::Code => "```".to_owned(),
        _ => String::new(),
    }
}

impl RichEditorView {
    /// One block of text: its marker or bar, and the paragraph.
    fn block(
        &self,
        tokens: &crate::theme::Tokens,
        frame: &Frame,
        index: usize,
        show_caret: bool,
        a11y: AccessibilityId,
        layout_changed: State<u64>,
    ) -> Element {
        let block = &frame.blocks[index];
        let kind = block.kind;
        if kind == Kind::Rule {
            let handle = self.handle.clone();
            return rect()
                .width(Size::fill())
                .height(Size::px(Dim::Hairline.px() + 16.0))
                .on_sized(move |event: Event<SizedEventData>| {
                    record(&handle, index, &event, layout_changed)
                })
                .main_align(Alignment::Center)
                .child(
                    rect()
                        .width(Size::fill())
                        .height(Size::px(1.0))
                        .background(DeskPaint::BarDivider.color(tokens)),
                )
                .into_element();
        }
        let holder = self.handle.state().holders[index].clone();
        let text = paragraph_text(block);
        let selection = frame.selection;
        let (start, end) = (selection.start(), selection.end());
        let highlights = if !selection.is_empty() && (start.block..=end.block).contains(&index) {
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
            Some(vec![(
                utf16_at_chars(&text, from),
                utf16_at_chars(&text, to),
            )])
        } else {
            None
        };
        let caret = (selection.is_empty() && selection.head.block == index && show_caret)
            .then(|| utf16_at_chars(&text, selection.head.offset));
        let mut paragraph = paragraph()
            .width(Size::fill())
            .font_family(crate::theme::font_family())
            .font_size(block_size(kind))
            .color(DeskPaint::Text.color(tokens))
            .holder(holder)
            .cursor_color(DeskPaint::Text.color(tokens))
            .highlight_color(DeskPaint::Selection.color(tokens))
            .cursor_index(caret)
            .highlights(highlights);
        if block.runs.is_empty() {
            paragraph = paragraph.span(Span::new("").font_size(block_size(kind)));
        }
        for run in &block.runs {
            paragraph = paragraph.span(span_of(tokens, kind, run.text.clone(), &run.style));
        }
        let handle = self.handle.clone();
        let paragraph = paragraph.on_sized(move |event: Event<SizedEventData>| {
            record(&handle, index, &event, layout_changed);
        });
        let _ = a11y;
        match kind {
            Kind::Bullet(depth) => {
                let glyph = if depth % 2 == 0 { "•" } else { "◦" };
                marker_row(
                    DESK_TEXT
                        .label_scaled(tokens, glyph, TEXT / 14.0)
                        .into_element(),
                    depth,
                    paragraph,
                )
            }
            Kind::Numbered(depth) => marker_row(
                DESK_TEXT
                    .label_scaled(tokens, format!("{}.", frame.numbers[index]), TEXT / 14.0)
                    .into_element(),
                depth,
                paragraph,
            ),
            Kind::Task { depth, done } => {
                let size = 14.0;
                let mut boxed = rect()
                    .width(Size::px(size))
                    .height(Size::px(size))
                    .margin((3.0, 0.0, 0.0, 0.0))
                    .corner_radius(3.0)
                    .border(
                        Border::new()
                            .width(1.5)
                            .alignment(BorderAlignment::Inner)
                            .fill(DeskPaint::Muted.color(tokens)),
                    )
                    .main_align(Alignment::Center)
                    .cross_align(Alignment::Center);
                if done {
                    boxed = boxed
                        .background(DeskPaint::Accent.color(tokens))
                        .child(symbolic_icon("object-select-symbolic").edge(10.0));
                }
                marker_row(boxed.into_element(), depth, paragraph)
            }
            // A bar at the leading edge, as tall as the text: the container's own left border.
            Kind::Quote => rect()
                .width(Size::fill())
                .padding((0.0, 0.0, 0.0, 12.0))
                .border(
                    Border::new()
                        .width(BorderWidth {
                            top: 0.0,
                            right: 0.0,
                            bottom: 0.0,
                            left: 3.0,
                        })
                        .alignment(BorderAlignment::Inner)
                        .fill(DeskPaint::Muted.color(tokens).with_a(140)),
                )
                .child(paragraph)
                .into_element(),
            Kind::Code => rect()
                .width(Size::fill())
                .padding(8.0)
                .corner_radius(6.0)
                .background(DeskPaint::Muted.color(tokens).with_a(30))
                .child(paragraph)
                .into_element(),
            Kind::Heading(_) => rect()
                .width(Size::fill())
                .margin((if index == 0 { 0.0 } else { GAP * 1.5 }, 0.0, 0.0, 0.0))
                .child(paragraph)
                .into_element(),
            _ => paragraph.into_element(),
        }
    }

    /// A table: its cells as a grid with a 1 px line between them, the first row in bold.
    fn table(
        &self,
        tokens: &crate::theme::Tokens,
        frame: &Frame,
        cells: std::ops::Range<usize>,
        show_caret: bool,
        layout_changed: State<u64>,
    ) -> Element {
        let line = DeskPaint::Outline.color(tokens);
        let mut rows: Vec<Vec<usize>> = Vec::new();
        for index in cells {
            if let Kind::Cell { column, .. } = frame.blocks[index].kind {
                if column == 0 {
                    rows.push(Vec::new());
                }
                if let Some(row) = rows.last_mut() {
                    row.push(index);
                }
            }
        }
        let selection = frame.selection;
        let mut grid = rect().width(Size::fill()).vertical().border(
            Border::new()
                .width(1.0)
                .alignment(BorderAlignment::Inner)
                .fill(line),
        );
        for (row_index, row) in rows.iter().enumerate() {
            let mut row_element = rect().horizontal().width(Size::fill());
            for index in row {
                let block = &frame.blocks[*index];
                let holder = self.handle.state().holders[*index].clone();
                let text = paragraph_text(block);
                let (start, end) = (selection.start(), selection.end());
                let highlights = (!selection.is_empty()
                    && (start.block..=end.block).contains(index))
                .then(|| {
                    let from = if *index == start.block {
                        start.offset
                    } else {
                        0
                    };
                    let to = if *index == end.block {
                        end.offset
                    } else {
                        block.len()
                    };
                    vec![(utf16_at_chars(&text, from), utf16_at_chars(&text, to))]
                });
                let caret = (selection.is_empty() && selection.head.block == *index && show_caret)
                    .then(|| utf16_at_chars(&text, selection.head.offset));
                let mut paragraph = paragraph()
                    .width(Size::fill())
                    .font_family(crate::theme::font_family())
                    .font_size(TEXT)
                    .color(DeskPaint::Text.color(tokens))
                    .holder(holder)
                    .cursor_color(DeskPaint::Text.color(tokens))
                    .highlight_color(DeskPaint::Selection.color(tokens))
                    .cursor_index(caret)
                    .highlights(highlights);
                if block.runs.is_empty() {
                    paragraph = paragraph.span(Span::new("").font_size(TEXT));
                }
                for run in &block.runs {
                    let mut style = run.style.clone();
                    style.bold |= row_index == 0;
                    paragraph =
                        paragraph.span(span_of(tokens, Kind::Paragraph, run.text.clone(), &style));
                }
                let handle = self.handle.clone();
                let at = *index;
                let paragraph = paragraph.on_sized(move |event: Event<SizedEventData>| {
                    record(&handle, at, &event, layout_changed);
                });
                row_element = row_element.child(
                    rect()
                        .width(Size::percent(100.0 / row.len() as f32))
                        .padding(6.0)
                        .border(
                            Border::new()
                                .width(0.5)
                                .alignment(BorderAlignment::Inner)
                                .fill(line),
                        )
                        .child(paragraph),
                );
            }
            grid = grid.child(row_element);
        }
        grid.into_element()
    }

    fn slash_menu(
        &self,
        tokens: &crate::theme::Tokens,
        state: &Slash,
        a11y: AccessibilityId,
        viewport: Placed,
        scale: f32,
        slash: State<Option<Slash>>,
    ) -> Element {
        let matches = commands::search(&state.query);
        let width = SLASH_WIDTH.min(viewport.width - 16.0);
        let height = SLASH_MAX
            .min(viewport.height - 16.0)
            .min(SLASH_CHROME + matches.len().max(1) as f32 * SLASH_ROW);
        // Under the caret's line, or above it when there is no room.
        let (cx, cy, line) = caret_in_view(&self.handle, scale).unwrap_or((8.0, 8.0, TEXT * 1.2));
        let x = cx.clamp(8.0, (viewport.width - width - 8.0).max(8.0));
        let y = if cy + line + height + 8.0 <= viewport.height {
            cy + line + 4.0
        } else {
            (cy - height - 4.0).max(8.0)
        };
        let mut rows: Vec<Element> = Vec::new();
        for (position, command) in matches.iter().enumerate() {
            rows.push(self.slash_row(tokens, command, position, state.selected, a11y, slash));
        }
        if rows.is_empty() {
            rows.push(
                rect()
                    .width(Size::fill())
                    .height(Size::px(SLASH_ROW))
                    .main_align(Alignment::Center)
                    .cross_align(Alignment::Center)
                    .child(DESK_TEXT.in_ink(Ink::Desk(DeskPaint::Muted)).label_scaled(
                        tokens,
                        "No matching commands",
                        13.0 / 14.0,
                    ))
                    .into_element(),
            );
        }
        let title = if state.query.is_empty() {
            "Insert a block or style".to_owned()
        } else {
            format!("Insert /{}", state.query)
        };
        let list = rect()
            .width(Size::fill())
            .height(Size::flex(1.0))
            .overflow(Overflow::Clip)
            .child(
                rect()
                    .position(
                        Position::new_absolute()
                            .left(0.0)
                            .top(-slash_scroll(state.selected, height)),
                    )
                    .width(Size::fill())
                    .vertical()
                    .children(rows),
            );
        let card = rect()
            .position(Position::new_absolute().left(x).top(y))
            .width(Size::px(width))
            .height(Size::px(height))
            .padding(6.0)
            .vertical()
            .spacing(4.0)
            .corner_radius(12.0)
            .background(DeskPaint::Popup.color(tokens))
            .border(
                Border::new()
                    .width(1.0)
                    .alignment(BorderAlignment::Inner)
                    .fill(DeskPaint::Outline.color(tokens)),
            )
            .child(
                rect().margin((4.0, 0.0, 0.0, 8.0)).child(
                    DESK_CAPTION
                        .label(tokens, title)
                        .max_lines(1)
                        .text_overflow(TextOverflow::Ellipsis),
                ),
            )
            .child(list)
            .child(
                rect().margin((0.0, 0.0, 4.0, 8.0)).child(
                    DESK_CAPTION
                        .label_scaled(tokens, "↑↓ Choose   Enter Insert   Esc Close", 11.0 / 12.0)
                        .max_lines(1),
                ),
            );
        card.into_element()
    }

    fn slash_row(
        &self,
        tokens: &crate::theme::Tokens,
        command: &SlashCommand,
        position: usize,
        selected: usize,
        a11y: AccessibilityId,
        mut slash: State<Option<Slash>>,
    ) -> Element {
        let lit = position == selected;
        let handle = self.handle.clone();
        let id = command.id;
        let today = jiff::Zoned::now().date().to_string();
        let glyph: Element = match command.glyph {
            commands::Glyph::Icon(name) => symbolic_icon(name)
                .paint(crate::desktop::paint(DeskPaint::Text))
                .edge(20.0)
                .into_element(),
            commands::Glyph::Label(text) => DESK_TEXT
                .label_scaled(tokens, text, 16.0 / 14.0)
                .font_weight(FontWeight::MEDIUM)
                .into_element(),
        };
        rect()
            .width(Size::fill())
            .height(Size::px(SLASH_ROW))
            .horizontal()
            .cross_align(Alignment::Center)
            .spacing(10.0)
            .padding((0.0, 6.0, 0.0, 6.0))
            .corner_radius(crate::style::desktop::inset_radius(12.0, 6.0))
            .maybe(lit, |row| {
                row.background(DeskPaint::Selection.color(tokens))
            })
            .on_pointer_enter(move |_| {
                let mut state = slash.peek().clone();
                if let Some(state) = &mut state
                    && state.selected != position
                {
                    state.selected = position;
                    slash.set(Some(state.clone()));
                }
            })
            .on_pointer_down(move |event: Event<PointerEventData>| {
                a11y.request_focus();
                let state = slash.peek().clone();
                slash.set(None);
                if let Some(state) = state {
                    run_slash(&handle, &state, id, &today);
                }
                event.stop_propagation();
            })
            .child(
                rect()
                    .width(Size::px(32.0))
                    .height(Size::px(24.0))
                    .main_align(Alignment::Center)
                    .cross_align(Alignment::Center)
                    .child(glyph),
            )
            .child(
                rect()
                    .width(Size::flex(1.0))
                    .vertical()
                    .spacing(2.0)
                    .child(
                        DESK_TEXT
                            .label(tokens, command.title)
                            .max_lines(1)
                            .text_overflow(TextOverflow::Ellipsis),
                    )
                    .child(
                        DESK_CAPTION
                            .label_scaled(tokens, command.hint, 11.0 / 12.0)
                            .max_lines(1)
                            .text_overflow(TextOverflow::Ellipsis),
                    ),
            )
            .into_element()
    }

    fn context_menu(
        &self,
        tokens: &crate::theme::Tokens,
        state: ContextMenu,
        a11y: AccessibilityId,
        viewport: Placed,
        context: State<Option<ContextMenu>>,
    ) -> Element {
        let rows: &[MenuRow] = if state.headings {
            HEADING_ROWS
        } else {
            MENU_ROWS
        };
        let content: f32 = rows
            .iter()
            .map(|row| MENU_ROW + if row.divider { MENU_DIVIDER } else { 0.0 })
            .sum();
        let height = (content + 2.0 * MENU_PAD).min((viewport.height - 16.0).max(MENU_ROW));
        let x = state
            .at
            .0
            .clamp(8.0, (viewport.width - MENU_WIDTH - 8.0).max(8.0));
        let y = state
            .at
            .1
            .clamp(8.0, (viewport.height - height - 8.0).max(8.0));
        let mut column = rect().width(Size::fill()).vertical();
        for (position, row) in rows.iter().enumerate() {
            column = column.child(self.menu_row(tokens, row, position, state, a11y, context));
        }
        let card = popup_card(
            rect()
                .width(Size::fill())
                .height(Size::px(height - 2.0 * MENU_PAD))
                .overflow(Overflow::Clip)
                .child(column),
        )
        .width_px(MENU_WIDTH)
        .inset(Space::new(MENU_PAD, MENU_PAD));
        // A press anywhere else closes it (the root's own press handler does), so the shield only keeps the press from the
        // text behind the card.
        rect()
            .position(Position::new_absolute().left(x).top(y))
            .on_pointer_down(move |event: Event<PointerEventData>| event.stop_propagation())
            .child(card)
            .into_element()
    }

    fn menu_row(
        &self,
        tokens: &crate::theme::Tokens,
        row: &MenuRow,
        position: usize,
        state: ContextMenu,
        a11y: AccessibilityId,
        mut context: State<Option<ContextMenu>>,
    ) -> Element {
        let handle = self.handle.clone();
        let enabled = menu_enabled(&handle, row.action, self.read_only);
        let lit = state.current == Some(position) && enabled;
        let action = row.action;
        let read_only = self.read_only;
        let mut title = DESK_SMALL.label(tokens, row.title).max_lines(1);
        match row.action {
            MenuAction::Toggle(Mark::Bold) => title = title.font_weight(FontWeight::BOLD),
            MenuAction::Toggle(Mark::Italic) => title = title.font_slant(FontSlant::Italic),
            MenuAction::Toggle(Mark::Strike) => {
                title = title.text_decoration(TextDecoration::LineThrough)
            }
            _ => {}
        }
        rect()
            .width(Size::fill())
            .height(Size::px(MENU_ROW))
            .margin((
                if row.divider && position > 0 {
                    MENU_DIVIDER
                } else {
                    0.0
                },
                0.0,
                0.0,
                0.0,
            ))
            .horizontal()
            .cross_align(Alignment::Center)
            .padding((0.0, 8.0, 0.0, 8.0))
            .corner_radius(14.0)
            .opacity(if enabled { 1.0 } else { 0.6 })
            .maybe(lit, |row| row.background(DeskPaint::Hover.color(tokens)))
            .on_pointer_enter(move |_| {
                let mut next = *context.peek();
                if let Some(menu) = &mut next
                    && menu.current != Some(position)
                {
                    menu.current = Some(position);
                    context.set(next);
                }
            })
            .on_pointer_down(move |event: Event<PointerEventData>| {
                a11y.request_focus();
                if enabled {
                    activate_menu(&handle, action, read_only, &mut context);
                }
                event.stop_propagation();
            })
            .child(rect().width(Size::flex(1.0)).child(title))
            .child(DESK_CAPTION.label(tokens, row.key).max_lines(1))
            .into_element()
    }
}

/// An element that scrolls the editor to the caret after a change, once the layout has measured what the change made.
fn follow_caret(handle: RichEditorHandle, layout_changed: State<u64>, bottom: f32) -> Element {
    #[derive(PartialEq)]
    struct Follow {
        handle: RichEditorHandle,
        layout: u64,
        bottom: f32,
    }
    impl Component for Follow {
        fn render(&self) -> impl IntoElement {
            let scale = *Platform::get().current_window().scale_factor.read() as f32;
            let edits = *self.handle.version.read();
            let handle = self.handle.clone();
            let bottom = self.bottom;
            use_side_effect_with_deps(&(self.layout, edits), move |_| {
                if !handle.state().follow {
                    return;
                }
                let Some((_, y, height)) = caret_in_view(&handle, scale) else {
                    return;
                };
                handle.state().follow = false;
                let (view, content, scroll) = {
                    let inner = handle.state();
                    (inner.viewport.height, inner.content_height, inner.scroll)
                };
                let room = view - bottom;
                let margin = PAD_Y.min(room / 4.0);
                let mut target = scroll;
                if y < margin {
                    target = scroll - (margin - y);
                } else if y + height > room - margin {
                    target = scroll + (y + height - (room - margin));
                }
                let target = target.clamp(0.0, (content - view + bottom).max(0.0));
                if (target - scroll).abs() > 0.5 {
                    handle.state().scroll = target;
                    handle.refresh();
                }
            });
            rect()
        }
    }
    Follow {
        handle,
        layout: *layout_changed.read(),
        bottom,
    }
    .into_element()
}

/// Counts a layout change, which draws the editor again.
fn bump(state: &mut State<u64>) {
    let next = state.peek().wrapping_add(1);
    state.set(next);
}

/// Remembers where the block's text was laid out.
fn record(
    handle: &RichEditorHandle,
    index: usize,
    event: &Event<SizedEventData>,
    mut changed: State<u64>,
) {
    let next = Placed {
        x: event.area.min_x(),
        y: event.area.min_y(),
        width: event.area.width(),
        height: event.area.height(),
    };
    let mut inner = handle.state();
    if let Some(place) = inner.placed.get_mut(index)
        && *place != next
    {
        *place = next;
        drop(inner);
        bump(&mut changed);
    }
}

/// The caret as `(x, y, height)` in the view's own coordinates.
fn caret_in_view(handle: &RichEditorHandle, scale: f32) -> Option<(f32, f32, f32)> {
    let head = handle.peek().selection().head;
    let text = handle
        .peek()
        .document()
        .blocks
        .get(head.block)
        .map(paragraph_text)?;
    let viewport = handle.state().viewport;
    handle.laid_out(head.block, |layout, placed| {
        let unit = utf16_at_chars(&text, head.offset);
        let rect: SkRect = layout.paragraph.cursor_rect(&text, unit, TextAlign::Left);
        (
            placed.x - viewport.x + rect.left / scale,
            placed.y - viewport.y + rect.top / scale,
            (rect.bottom - rect.top) / scale,
        )
    })
}

fn scroll_by(handle: &RichEditorHandle, delta: f32) {
    {
        let mut inner = handle.state();
        let max = (inner.content_height - inner.viewport.height + BOTTOM).max(0.0);
        inner.scroll = (inner.scroll + delta).clamp(0.0, max);
        inner.follow = false;
    }
    handle.refresh();
}

/// The character under a point of the window.
fn pos_at(handle: &RichEditorHandle, x: f32, y: f32, scale: f32) -> Option<Pos> {
    let block = {
        let inner = handle.state();
        // Blocks that are laid out nowhere (a rule) cannot hold a caret: they are passed over.
        let candidates: Vec<Placed> = inner
            .placed
            .iter()
            .enumerate()
            .map(|(index, place)| {
                if inner.editor.document().blocks[index].kind.has_text() {
                    *place
                } else {
                    Placed::default()
                }
            })
            .collect();
        block_at(&candidates, y)?
    };
    let text = handle.peek().document().blocks[block].text();
    handle.laid_out(block, |layout, placed| {
        let local_x = ((x - placed.x) * scale).max(0.0);
        let local_y = ((y - placed.y) * scale).clamp(0.0, layout.paragraph.height());
        let unit = layout
            .paragraph
            .cursor_index_at_point((f64::from(local_x), f64::from(local_y)));
        Pos::new(block, chars_at_utf16(&text, unit))
    })
}

fn pos_in_selection(handle: &RichEditorHandle, x: f32, y: f32, scale: f32) -> bool {
    let Some(at) = pos_at(handle, x, y, scale) else {
        return false;
    };
    let selection = handle.peek().selection();
    selection.start() <= at && at <= selection.end()
}

/// The address of the link under `at`.
fn link_at(handle: &RichEditorHandle, at: Pos) -> Option<String> {
    let editor = handle.peek();
    let block = editor.document().blocks.get(at.block)?;
    let mut seen = 0;
    for run in &block.runs {
        let count = run.text.chars().count();
        if at.offset >= seen && at.offset < seen + count {
            return run.style.link.clone();
        }
        seen += count;
    }
    None
}

/// The task whose box is under the point, if any.
fn task_box_at(handle: &RichEditorHandle, x: f32, y: f32) -> Option<usize> {
    let inner = handle.state();
    for (index, block) in inner.editor.document().blocks.iter().enumerate() {
        if let Kind::Task { depth, .. } = block.kind {
            let place = inner.placed.get(index)?;
            let left = place.x - MARKER + 2.0;
            let _ = depth;
            if x >= left && x <= place.x - 2.0 && y >= place.y && y <= place.y + TEXT * 1.4 {
                return Some(index);
            }
        }
    }
    None
}

/// How far the slash menu's list is scrolled so that row `selected` is in view.
fn slash_scroll(selected: usize, height: f32) -> f32 {
    let list = (height - SLASH_CHROME + 18.0).max(SLASH_ROW);
    let bottom = (selected as f32 + 1.0) * SLASH_ROW;
    (bottom - list).max(0.0)
}

fn menu_enabled(handle: &RichEditorHandle, action: MenuAction, read_only: bool) -> bool {
    let editor = handle.peek();
    let selecting = !editor.selection().is_empty();
    match action {
        MenuAction::Undo => !read_only && editor.can_undo(),
        MenuAction::Redo => !read_only && editor.can_redo(),
        MenuAction::Cut => !read_only && selecting,
        MenuAction::Copy => selecting,
        MenuAction::Paste => !read_only && Clipboard::get().is_ok_and(|text| !text.is_empty()),
        MenuAction::SelectAll => !editor.document().is_blank(),
        MenuAction::Toggle(_) | MenuAction::Format(_) => !read_only,
        MenuAction::Headings | MenuAction::Back => true,
    }
}

fn activate_menu(
    handle: &RichEditorHandle,
    action: MenuAction,
    read_only: bool,
    context: &mut State<Option<ContextMenu>>,
) {
    match action {
        MenuAction::Headings | MenuAction::Back => {
            let mut next = *context.peek();
            if let Some(menu) = &mut next {
                menu.headings = action == MenuAction::Headings;
                menu.current = Some(usize::from(menu.headings));
            }
            context.set(next);
            return;
        }
        _ => {}
    }
    context.set(None);
    match action {
        MenuAction::Cut if !read_only => {
            if let Some(text) = handle.update(|editor| editor.cut()) {
                let _ = Clipboard::set(text);
            }
        }
        MenuAction::Copy => {
            let text = handle.peek().selected_text();
            if !text.is_empty() {
                let _ = Clipboard::set(text);
            }
        }
        MenuAction::Paste if !read_only => {
            if let Ok(text) = Clipboard::get() {
                handle.update(|editor| editor.insert_text(&text));
            }
        }
        _ if read_only => {}
        other => {
            handle.update(|editor| editor.apply_action(other));
        }
    }
}

/// Runs a slash command: the text of the token goes, and the command applies there.
fn run_slash(handle: &RichEditorHandle, slash: &Slash, id: &'static str, today: &str) {
    handle.update(|editor| {
        let head = editor.selection().head;
        if head.block != slash.block {
            return false;
        }
        editor.run_command(id, slash.start, today)
    });
}

/// Opens, moves and closes the slash menu after something happened at the caret. `typed` is a character just typed.
fn update_slash(handle: &RichEditorHandle, slash: &mut State<Option<Slash>>, typed: bool) {
    let editor = handle.peek();
    let selection = editor.selection();
    let head = selection.head;
    let block = &editor.document().blocks[head.block];
    let before = block.text_in(0, head.offset);
    let current = commands::token(&before);
    let open = slash.peek().clone();
    let closes = !selection.is_empty()
        || block.kind == Kind::Code
        || current.is_none()
        || matches!(&open, Some(state) if state.start != current.as_ref().map_or(usize::MAX, |token| token.0) || state.block != head.block);
    if closes {
        if open.is_some() {
            slash.set(None);
        }
        return;
    }
    let (start, query) = current.expect("checked above");
    match open {
        None if typed && before.ends_with('/') => {
            slash.set(Some(Slash {
                block: head.block,
                start,
                query,
                selected: 0,
            }));
        }
        Some(state) if state.query != query => {
            slash.set(Some(Slash {
                query,
                selected: 0,
                ..state
            }));
        }
        _ => {}
    }
}

#[allow(clippy::too_many_arguments)]
fn on_key(
    handle: &RichEditorHandle,
    key: &Key,
    modifiers: Modifiers,
    read_only: bool,
    today: &str,
    slash: &mut State<Option<Slash>>,
    context: &mut State<Option<ContextMenu>>,
    scale: f32,
) -> bool {
    // The slash menu has the first say.
    let open_menu = slash.peek().clone();
    if let Some(state) = open_menu {
        let count = commands::search(&state.query).len();
        match key {
            Key::Named(NamedKey::Escape) => {
                slash.set(None);
                return true;
            }
            Key::Named(NamedKey::ArrowUp | NamedKey::ArrowDown) if count > 0 => {
                let down = matches!(key, Key::Named(NamedKey::ArrowDown));
                let next = (state.selected + if down { 1 } else { count - 1 }) % count;
                slash.set(Some(Slash {
                    selected: next,
                    ..state
                }));
                return true;
            }
            Key::Named(NamedKey::Enter | NamedKey::Tab) => {
                if let Some(command) = commands::search(&state.query).get(state.selected) {
                    slash.set(None);
                    run_slash(handle, &state, command.id, today);
                }
                return true;
            }
            _ => {}
        }
    }
    let open_context = *context.peek();
    if let Some(menu) = open_context {
        return menu_key(handle, key, menu, read_only, context);
    }
    let shift = modifiers.contains(Modifiers::SHIFT);
    let ctrl = modifiers.contains(Modifiers::CONTROL);
    let alt = modifiers.contains(Modifiers::ALT);
    if modifiers.contains(Modifiers::META) {
        return false;
    }
    // The menu key and Shift+F10 open the context menu at the caret.
    if matches!(key, Key::Named(NamedKey::ContextMenu))
        || (shift && matches!(key, Key::Named(NamedKey::F10)))
    {
        let (x, y, height) = caret_in_view(handle, scale).unwrap_or((8.0, 8.0, TEXT));
        slash.set(None);
        context.set(Some(ContextMenu {
            at: (x, y + height),
            headings: false,
            current: Some(0),
        }));
        return true;
    }
    // Moves keep the goal column of Up and Down only for those two keys.
    let vertical = matches!(
        key,
        Key::Named(NamedKey::ArrowUp | NamedKey::ArrowDown | NamedKey::PageUp | NamedKey::PageDown)
    );
    if !vertical {
        handle.state().goal_x = None;
    }
    let edited = |handle: &RichEditorHandle, slash: &mut State<Option<Slash>>, typed: bool| {
        update_slash(handle, slash, typed);
    };
    match key {
        Key::Named(named) => match named {
            NamedKey::ArrowLeft | NamedKey::ArrowRight => {
                let forward = *named == NamedKey::ArrowRight;
                handle.update(|editor| editor.move_horizontal(forward, ctrl, shift));
                edited(handle, slash, false);
                true
            }
            NamedKey::ArrowUp | NamedKey::ArrowDown => {
                move_vertical(handle, *named == NamedKey::ArrowDown, shift, scale, None);
                edited(handle, slash, false);
                true
            }
            NamedKey::PageUp | NamedKey::PageDown => {
                let page = handle.state().viewport.height - 48.0;
                move_vertical(
                    handle,
                    *named == NamedKey::PageDown,
                    shift,
                    scale,
                    Some(page),
                );
                edited(handle, slash, false);
                true
            }
            NamedKey::Home => {
                if ctrl {
                    handle.update(|editor| editor.start_of_document(shift));
                } else {
                    move_to_line_edge(handle, true, shift, scale);
                }
                edited(handle, slash, false);
                true
            }
            NamedKey::End => {
                if ctrl {
                    handle.update(|editor| editor.end_of_document(shift));
                } else {
                    move_to_line_edge(handle, false, shift, scale);
                }
                edited(handle, slash, false);
                true
            }
            NamedKey::Backspace if !read_only => {
                let word = ctrl;
                handle.update(|editor| {
                    if word {
                        editor.delete_word(true)
                    } else {
                        editor.backspace()
                    }
                });
                edited(handle, slash, false);
                true
            }
            NamedKey::Delete if !read_only => {
                handle.update(|editor| {
                    if ctrl {
                        editor.delete_word(false)
                    } else if shift {
                        editor.cut().is_some()
                    } else {
                        editor.delete_forward()
                    }
                });
                edited(handle, slash, false);
                true
            }
            NamedKey::Enter if !read_only => {
                if !shift && handle.update(|editor| editor.finish_link()) {
                    return true;
                }
                handle.update(|editor| {
                    if shift {
                        editor.enter_soft()
                    } else {
                        editor.enter()
                    }
                });
                edited(handle, slash, false);
                true
            }
            NamedKey::Tab if !read_only => {
                if !handle.update(|editor| editor.next_cell(shift))
                    && !handle.update(|editor| editor.indent(shift))
                    && !shift
                {
                    handle.update(|editor| editor.insert_text("\t"));
                }
                true
            }
            NamedKey::Escape => {
                let selection = handle.peek().selection();
                if selection.is_empty() {
                    false
                } else {
                    handle.update(|editor| editor.move_to(selection.head, false));
                    true
                }
            }
            _ => false,
        },
        Key::Character(text) => {
            let single = text.chars().next().filter(|_| text.chars().count() == 1);
            if ctrl && !alt {
                let letter = single.map(|character| character.to_ascii_lowercase());
                return match letter {
                    Some('z') if !read_only => {
                        handle.update(|editor| if shift { editor.redo() } else { editor.undo() });
                        edited(handle, slash, false);
                        true
                    }
                    Some('y') if !read_only => {
                        handle.update(|editor| editor.redo());
                        edited(handle, slash, false);
                        true
                    }
                    Some('b') if !read_only => {
                        handle.update(|editor| editor.toggle(Mark::Bold));
                        true
                    }
                    Some('i') if !read_only => {
                        handle.update(|editor| editor.toggle(Mark::Italic));
                        true
                    }
                    Some('a') => {
                        handle.update(|editor| editor.select_all());
                        true
                    }
                    Some('c') => {
                        let text = handle.peek().selected_text();
                        if !text.is_empty() {
                            let _ = Clipboard::set(text);
                        }
                        true
                    }
                    Some('x') if !read_only => {
                        if let Some(text) = handle.update(|editor| editor.cut()) {
                            let _ = Clipboard::set(text);
                        }
                        edited(handle, slash, false);
                        true
                    }
                    Some('v') if !read_only => {
                        if let Ok(text) = Clipboard::get() {
                            handle.update(|editor| editor.insert_text(&text));
                            edited(handle, slash, false);
                        }
                        true
                    }
                    _ => false,
                };
            }
            if alt || read_only {
                return false;
            }
            handle.update(|editor| editor.type_text(text));
            edited(handle, slash, true);
            true
        }
    }
}

/// The keys of the open context menu.
fn menu_key(
    handle: &RichEditorHandle,
    key: &Key,
    menu: ContextMenu,
    read_only: bool,
    context: &mut State<Option<ContextMenu>>,
) -> bool {
    let rows: &[MenuRow] = if menu.headings {
        HEADING_ROWS
    } else {
        MENU_ROWS
    };
    let enabled = |position: usize| menu_enabled(handle, rows[position].action, read_only);
    let step = |from: Option<usize>, forward: bool| -> Option<usize> {
        let count = rows.len();
        let mut at = from;
        for _ in 0..count {
            at = Some(match (at, forward) {
                (None, true) => 0,
                (None, false) => count - 1,
                (Some(current), true) => (current + 1) % count,
                (Some(current), false) => (current + count - 1) % count,
            });
            if at.is_some_and(&enabled) {
                return at;
            }
        }
        from
    };
    match key {
        Key::Named(NamedKey::Escape) => {
            if menu.headings {
                activate_menu(handle, MenuAction::Back, read_only, context);
            } else {
                context.set(None);
            }
        }
        Key::Named(NamedKey::ArrowDown) => context.set(Some(ContextMenu {
            current: step(menu.current, true),
            ..menu
        })),
        Key::Named(NamedKey::ArrowUp) => context.set(Some(ContextMenu {
            current: step(menu.current, false),
            ..menu
        })),
        Key::Named(NamedKey::Home) => context.set(Some(ContextMenu {
            current: step(None, true),
            ..menu
        })),
        Key::Named(NamedKey::End) => context.set(Some(ContextMenu {
            current: step(None, false),
            ..menu
        })),
        Key::Named(NamedKey::ArrowRight) if !menu.headings => {
            activate_menu(handle, MenuAction::Headings, read_only, context);
        }
        Key::Named(NamedKey::ArrowLeft) if menu.headings => {
            activate_menu(handle, MenuAction::Back, read_only, context);
        }
        Key::Named(NamedKey::Enter) => {
            if let Some(position) = menu.current.filter(|position| enabled(*position)) {
                activate_menu(handle, rows[position].action, read_only, context);
            }
        }
        Key::Character(text) if text == " " => {
            if let Some(position) = menu.current.filter(|position| enabled(*position)) {
                activate_menu(handle, rows[position].action, read_only, context);
            }
        }
        _ => {}
    }
    true
}

/// A caret move by lines: Up and Down, and Page Up and Down (`page` px). The x the run of moves started at is kept.
fn move_vertical(
    handle: &RichEditorHandle,
    down: bool,
    extend: bool,
    scale: f32,
    page: Option<f32>,
) {
    let Some((cx, cy, height)) = caret_in_view(handle, scale) else {
        return;
    };
    let viewport = handle.state().viewport;
    let goal = *handle.state().goal_x.get_or_insert(viewport.x + cx);
    // A point one line (or a page) above or below the caret's line.
    let step = page.unwrap_or(height);
    let y = viewport.y + cy + height / 2.0 + if down { step } else { -step };
    let head = handle.peek().selection().head;
    let blocks = handle.peek().document().blocks.len();
    let target = pos_at(handle, goal, y, scale);
    let moved = match target {
        // Past the last line there is nowhere to go but the end of the document, and past the first the start of it.
        Some(at) if at != head => Some(at),
        _ if down && head.block + 1 >= blocks => None,
        _ => None,
    };
    handle.update(|editor| match moved {
        Some(at) => editor.move_to(at, extend),
        None if down => editor.end_of_document(extend),
        None => editor.start_of_document(extend),
    });
    // `update` keeps the caret in view; the goal column survives it.
    handle.state().goal_x = Some(goal);
}

/// Home and End: the start and end of the caret's line of text.
fn move_to_line_edge(handle: &RichEditorHandle, start: bool, extend: bool, scale: f32) {
    let head = handle.peek().selection().head;
    let text = handle.peek().document().blocks[head.block].text();
    let unit = utf16_at_chars(&text, head.offset);
    let edge = handle.laid_out(head.block, |layout, _| {
        let metrics = layout.paragraph.get_line_metrics();
        let _ = scale;
        let line = metrics
            .iter()
            .find(|line| unit >= line.start_index && unit <= line.end_index)
            .or(metrics.last())?;
        Some(if start {
            line.start_index
        } else {
            line.end_excluding_whitespaces.max(line.start_index)
        })
    });
    let offset = match edge.flatten() {
        Some(unit) => chars_at_utf16(&text, unit),
        None if start => 0,
        None => text.chars().count(),
    };
    handle.update(|editor| editor.move_to(Pos::new(head.block, offset), extend));
}
