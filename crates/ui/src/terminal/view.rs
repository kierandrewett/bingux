//! The terminal view: the grid drawn, and the keys, pointer and wheel turned into what a terminal does with them.
//!
//! The view is one box with a drawn fill and the keyboard focus. It reads a [`TerminalSession`] under the session's lock
//! only while it paints or answers a pointer event, and it never waits for the program: output arrives on the session's
//! threads, which wake the view through [`Updates`](super::session::Updates). The view sizes the grid to the room it has,
//! in whole cells, whenever that room or the font changes.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use freya::engine::prelude::{FontCollection, FontMgr};
use freya::prelude::*;
use rio_vt::crosswords::pos::Side;

use super::keys::{KeyAction, key_action};
use super::mouse::TerminalMouseButton;
use super::paint::{Geometry, MARGIN, Painter, Screen, measure};
use super::palette::TerminalPalette;
use super::session::{SelectionUnit, SessionState, TerminalSession};
use crate::component::ComponentName;
use crate::drag::is_touch;
use crate::input::held_modifiers;
use crate::style::painted;
use crate::surface::use_tokens;
use crate::typography::{mono_family, terminal_family};

/// Its size in px: 10.5 pt at 96 dpi.
pub const DEFAULT_SIZE: f32 = 14.0;
/// A wheel notch scrolls this many lines.
const LINES_PER_NOTCH: f32 = 3.0;
/// Two presses this close in time and in px are a double or triple click.
const MULTI_CLICK: Duration = Duration::from_millis(400);
const MULTI_CLICK_SLOP: f64 = 5.0;

thread_local! {
    /// The system's fonts, for measuring where no window provides a collection.
    static SYSTEM_FONTS: FontCollection = {
        let mut fonts = FontCollection::new();
        fonts.set_default_font_manager(FontMgr::default(), None);
        fonts
    };
}

/// The session's state, drawn again whenever it changes: the hook an owner uses to show that the shell exited.
pub fn use_session_state(session: &TerminalSession) -> SessionState {
    let version = use_session_updates(session);
    let _ = *version.read();
    session.state()
}

/// A counter that changes whenever `session` does, so a component that reads the session draws again.
fn use_session_updates(session: &TerminalSession) -> State<u64> {
    let version = use_state(|| 0u64);
    let subscription = use_hook(|| Rc::new(RefCell::new(None::<(TerminalSession, TaskHandle)>)));
    let mut slot = subscription.borrow_mut();
    if slot.as_ref().is_none_or(|(held, _)| held != session) {
        if let Some((_, task)) = slot.take() {
            task.try_cancel();
        }
        let updates = session.updates();
        let mut version = version;
        let task = spawn(async move {
            while updates.next().await.is_some() {
                let next = version.peek().wrapping_add(1);
                version.set(next);
            }
        });
        *slot = Some((session.clone(), task));
    }
    version
}

/// A terminal for `session`: draws its grid and sends it the keys.
///
/// ```ignore
/// let session = use_hook(|| TerminalSession::spawn(TerminalConfig::shell()));
/// terminal(session).label("Sidebar terminal")
/// ```
pub fn terminal(session: TerminalSession) -> TerminalView {
    TerminalView {
        session,
        palette: None,
        family: None,
        size: DEFAULT_SIZE,
        label: String::new(),
        a11y_id: None,
        on_measured: None,
    }
}

/// See [`terminal`].
#[derive(Clone, PartialEq)]
pub struct TerminalView {
    session: TerminalSession,
    palette: Option<TerminalPalette>,
    family: Option<String>,
    size: f32,
    label: String,
    a11y_id: Option<AccessibilityId>,
    on_measured: Option<EventHandler<CellSize>>,
}

/// The size of one cell of the grid, in logical px.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CellSize {
    pub width: f32,
    pub height: f32,
}

impl TerminalView {
    /// The colours; the desktop's tokens when not set.
    pub fn palette(mut self, palette: TerminalPalette) -> Self {
        self.palette = Some(palette);
        self
    }

    /// The first font tried, before the terminal's face ([`terminal_family`]), the shell's monospace face and the system's monospace fonts.
    pub fn font_family(mut self, family: impl Into<String>) -> Self {
        self.family = Some(family.into());
        self
    }

    /// The text size in px.
    pub fn font_size(mut self, size: f32) -> Self {
        self.size = size;
        self
    }

    /// The terminal's name for a screen reader.
    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.label = label.into();
        self
    }

    /// The accessibility id, so the owner can give the terminal the keyboard.
    pub fn a11y_id(mut self, id: AccessibilityId) -> Self {
        self.a11y_id = Some(id);
        self
    }

    /// Told the size of a cell whenever it changes (the font, or the display's scale): what an owner needs to size a window
    /// to a number of columns and rows.
    pub fn on_measured(mut self, handler: impl Into<EventHandler<CellSize>>) -> Self {
        self.on_measured = Some(handler.into());
        self
    }

    fn families(&self) -> Vec<String> {
        families_of(self.family.as_deref())
    }
}

/// The families a terminal draws with: `first` when it has one, then the terminal's face ([`terminal_family`]), the shell's
/// monospace face and the system's monospace fonts.
fn families_of(first: Option<&str>) -> Vec<String> {
    first
        .map(str::to_owned)
        .into_iter()
        .chain([terminal_family().to_owned(), mono_family().to_owned()])
        .chain(
            freya_core::style::default_fonts::default_monospace_fonts()
                .into_iter()
                .map(|family| family.to_string()),
        )
        .collect()
}

/// Makes in `fonts` what the first measure and the first paint of a terminal in its default font ask the text engine for: the four
/// faces and the cell's metrics. Resolving a face is a search of the system's fonts that takes tens of milliseconds the first time
/// in a process, so a host that knows a terminal is coming does it on its warm-up thread, in the engine its roots will take.
pub(crate) fn warm_fonts(fonts: &mut FontCollection) {
    super::paint::warm(fonts, &families_of(None), DEFAULT_SIZE);
}

/// How a press continues the one before it.
#[derive(Default)]
struct Presses {
    last: Option<(Instant, (f64, f64), u8)>,
    dragging: bool,
}

/// The cell under a point of the view, and which half of it.
fn cell_at(geometry: Geometry, x: f32, y: f32) -> (usize, usize, Side) {
    let column = ((x - MARGIN) / geometry.width).max(0.0);
    let row = ((y - MARGIN) / geometry.height).max(0.0);
    let side = if column.fract() < 0.5 {
        Side::Left
    } else {
        Side::Right
    };
    (row as usize, column as usize, side)
}

impl Component for TerminalView {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let own_id = use_a11y();
        let a11y = self.a11y_id.unwrap_or(own_id);
        let focus = use_focus(a11y);
        let focused = focus().is_focused();
        let version = use_session_updates(&self.session);
        let _ = *version.read();
        let mut room = use_state(|| (0.0f32, 0.0f32));
        let mut origin = use_state(|| (0.0f32, 0.0f32));
        let presses = use_hook(|| Rc::new(RefCell::new(Presses::default())));
        let wheel_remainder = use_hook(|| Rc::new(Cell::new(0.0f32)));
        // The cell the pointer was last over: where a wheel notch is reported to a program that asked for the mouse.
        let hovered = use_hook(|| Rc::new(Cell::new((0usize, 0usize))));

        let scale = *Platform::get().current_window().scale_factor.read() as f32;
        let families = self.families();
        let geometry = {
            let mut fonts = try_consume_root_context::<FontCollection>()
                .unwrap_or_else(|| SYSTEM_FONTS.with(Clone::clone));
            measure(&mut fonts, &families, self.size, scale).unwrap_or(Geometry {
                width: self.size * 0.6,
                height: (self.size * 1.2).ceil(),
                ascent: self.size,
            })
        };
        let palette = self
            .palette
            .unwrap_or_else(|| TerminalPalette::desktop(&tokens));
        let cell_size = CellSize {
            width: geometry.width,
            height: geometry.height,
        };
        let on_measured = self.on_measured.clone();
        use_side_effect_with_deps(&cell_size, move |size: &CellSize| {
            if let Some(on_measured) = &on_measured {
                on_measured.call(*size);
            }
        });

        // The grid is as large as the room allows, in whole cells.
        let (columns, rows) = geometry.grid(*room.read());
        let session = self.session.clone();
        use_side_effect_with_deps(
            &(columns, rows, self.session.clone()),
            move |(columns, rows, session): &(u16, u16, TerminalSession)| {
                session.resize(*columns, *rows);
            },
        );
        let reports = self.session.clone();
        use_side_effect_with_deps(&focused, move |focused: &bool| {
            reports.focus_changed(*focused);
        });

        let painter = Painter {
            screen: Rc::new(Screen::of(&self.session)),
            palette,
            families,
            size: self.size,
            geometry,
            focused,
        };
        let spoken = self.session.screen_text();
        let uses_mouse = self.session.program_uses_mouse();

        let key_session = session.clone();
        let on_key_down = move |event: Event<KeyboardEventData>| {
            if !a11y.is_focused() {
                return;
            }
            let Some(action) = key_action(&event.key, event.modifiers, key_session.mode()) else {
                return;
            };
            match action {
                KeyAction::Send(bytes) => key_session.write(&bytes),
                KeyAction::Scroll(by) => key_session.scroll(by),
                KeyAction::Copy => {
                    if let Some(text) = key_session.selected_text() {
                        let _ = Clipboard::set(text);
                    }
                }
                KeyAction::Paste => {
                    if let Ok(text) = Clipboard::get() {
                        key_session.paste(&text);
                    }
                }
            }
            event.stop_propagation();
            event.prevent_default();
        };

        let down_session = session.clone();
        let down_presses = presses.clone();
        let on_pointer_down = move |event: Event<PointerEventData>| {
            a11y.request_focus();
            let at = event.element_location();
            let global = event.global_location();
            let (row, column, side) = cell_at(geometry, at.x as f32, at.y as f32);
            let button = match event.button() {
                Some(MouseButton::Right) => TerminalMouseButton::Right,
                Some(MouseButton::Middle) => TerminalMouseButton::Middle,
                _ => TerminalMouseButton::Left,
            };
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
            state.dragging = true;
            let unit = match count {
                2 => SelectionUnit::Word,
                3 => SelectionUnit::Line,
                _ => SelectionUnit::Cell,
            };
            // A touch selects nothing by dragging: it scrolls, which is the wheel's.
            let unit = if is_touch(&event) {
                SelectionUnit::Cell
            } else {
                unit
            };
            down_session.mouse_down(row, column, side, button, unit, held_modifiers());
            event.stop_propagation();
        };

        let hover_session = session.clone();
        let hover_presses = presses.clone();
        let hover_cell = hovered.clone();
        let on_pointer_move = move |event: Event<PointerEventData>| {
            // A drag is followed from anywhere in the window, by the handler below.
            if hover_presses.borrow().dragging {
                return;
            }
            let at = event.element_location();
            let (row, column, side) = cell_at(geometry, at.x as f32, at.y as f32);
            hover_cell.set((row, column));
            hover_session.mouse_move(row, column, side, held_modifiers());
        };

        let drag_session = session.clone();
        let drag_presses = presses.clone();
        let on_global_pointer_move = move |event: Event<PointerEventData>| {
            if !drag_presses.borrow().dragging {
                return;
            }
            let global = event.global_location();
            let (ox, oy) = *origin.peek();
            let (width, height) = *room.peek();
            let x = (global.x as f32 - ox).clamp(0.0, width);
            let y = (global.y as f32 - oy).clamp(0.0, height);
            let (row, column, side) = cell_at(geometry, x, y);
            drag_session.mouse_move(row, column, side, held_modifiers());
        };

        let up_session = session.clone();
        let up_presses = presses.clone();
        let on_global_pointer_up = move |event: Event<PointerEventData>| {
            let mut state = up_presses.borrow_mut();
            if !state.dragging {
                return;
            }
            state.dragging = false;
            let global = event.global_location();
            let (ox, oy) = *origin.peek();
            let (width, height) = *room.peek();
            let x = (global.x as f32 - ox).clamp(0.0, width);
            let y = (global.y as f32 - oy).clamp(0.0, height);
            let (row, column, _) = cell_at(geometry, x, y);
            let button = match event.button() {
                Some(MouseButton::Right) => TerminalMouseButton::Right,
                Some(MouseButton::Middle) => TerminalMouseButton::Middle,
                _ => TerminalMouseButton::Left,
            };
            up_session.mouse_up(row, column, button, held_modifiers());
        };

        let wheel_session = session.clone();
        let on_wheel = move |event: Event<WheelEventData>| {
            if event.phase.is_end() {
                return;
            }
            // Positive is up. A notch is three lines; a touchpad's pixels add up to rows.
            let lines = if event.source == WheelSource::Line {
                event.delta_y as f32 / freya_core::bingux_input::wheel_step() as f32
                    * LINES_PER_NOTCH
            } else {
                event.delta_y as f32 / geometry.height
            };
            let total = wheel_remainder.get() + lines;
            let whole = total.trunc();
            wheel_remainder.set(total - whole);
            if whole != 0.0 {
                let (row, column) = hovered.get();
                wheel_session.wheel(whole as i32, row, column, held_modifiers());
            }
            event.stop_propagation();
        };

        painted(
            rect()
                .component("Terminal")
                .width(Size::fill())
                .height(Size::fill())
                .a11y_id(a11y)
                .a11y_focusable(true)
                .a11y_role(AccessibilityRole::Terminal)
                .a11y_alt(self.label.clone())
                .a11y_builder(move |node| node.set_value(spoken.clone()))
                .cursor(if uses_mouse {
                    CursorIcon::Default
                } else {
                    CursorIcon::Text
                })
                .on_sized(move |event: Event<SizedEventData>| {
                    let next = (event.area.width(), event.area.height());
                    if *room.peek() != next {
                        room.set(next);
                    }
                    let corner = (event.area.min_x(), event.area.min_y());
                    if *origin.peek() != corner {
                        origin.set(corner);
                    }
                })
                .on_key_down(on_key_down)
                .on_pointer_down(on_pointer_down)
                .on_pointer_move(on_pointer_move)
                .on_global_pointer_move(on_global_pointer_move)
                .on_global_pointer_up(on_global_pointer_up)
                .on_wheel(on_wheel),
            move |context| painter.draw(context),
        )
    }
}
