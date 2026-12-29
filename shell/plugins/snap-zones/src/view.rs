//! What snap assist shows (`SnapAssist.qml`): the corner marks, the highlight on the place a drop tiles to, the outlines Control
//! shows, the small bar and the card of layouts.
//!
//! Every piece is a popup of the host, a free card that nothing catches a click for, and its look is the node's: a corner radius, a
//! fill and a border the compositor draws. What moves is moved by the compositor (opacity, place and size are timed writes), so a
//! pointer that is dragging a window never waits for the plugin to draw a frame of a motion.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

use bingux_shell_host::embed::{EmbedContent, chrome_look};
use bingux_shell_host::{
    Attach, Caps, Content, Curve, Damage, Frame, Handle, Input, Look, Motion, PopupId, PopupMotion,
    PopupSpec, Rgba, Waker,
};
use bingux_ui::desktop::{PopupChrome, desktop_scope, flat_desktop_scope};
use bingux_ui::embed::view::{
    Border, BorderAlignment, BorderWidth, ChildrenExt, Component, ContainerPositionExt,
    ContainerSizeExt, DecorationExt, Element, IntoElement, KeyExt, Position, Size, rect,
};
use bingux_ui::embed::{Appearance, Shared};
use bingux_ui::prelude::use_tokens;
use bingux_ui::style::{Desk, DeskPaint, Tw, fill, rounded_px};
use bingux_ui::theme::{Tokens, accent_named};

use crate::layouts::{Layout, Rect};
use crate::model::{MINI, Model, PAD, STEP};

/// The curve of every motion here (`Easing.OutCubic`).
const CURVE: Curve = Curve::OutCubic;
/// The marks at the corners: 28 pixels long, 3 thick, 8 pixels in from the work area.
const MARK: f32 = 28.0;
const MARK_THICK: f32 = 3.0;
const MARK_INSET: f64 = 8.0;
/// The small bar and what it grows to.
const BAR: (f64, f64) = (56.0, 5.0);
const PILL_OPEN: (f64, f64) = (76.0, 18.0);

/// The tokens a card is drawn with: the desktop's scheme and accent, or the flat palette on a renderer with no blur.
fn tokens(appearance: &Appearance, caps: &Caps) -> Tokens {
    let tokens = Tokens::new(
        accent_named(&appearance.accent).unwrap_or("blue"),
        appearance.scheme,
        false,
    );
    if caps.program {
        tokens
    } else {
        tokens.flat_desktop()
    }
}

fn rgba(colour: bingux_ui::embed::view::Color, alpha: f32) -> Rgba {
    let kept = f32::from(colour.a()) / 255.0;
    Rgba::new(
        colour.r(),
        colour.g(),
        colour.b(),
        (kept * alpha * 255.0).round().clamp(0.0, 255.0) as u8,
    )
}

fn node_border(width: f64, colour: Rgba) -> bingux_shell_host::Border {
    bingux_shell_host::Border {
        width,
        offset: 0.0,
        colour,
        inset: true,
    }
}

/// A node that is only its look.
fn looked(
    look: impl Fn(&Appearance, &Caps) -> Look + 'static,
    size: (f64, f64),
    caps: &Caps,
) -> (EmbedContent, Look) {
    let mut root = EmbedContent::new(
        move || {
            rect()
                .width(Size::px(size.0 as f32))
                .height(Size::px(size.1 as f32))
        },
        (size.0 as f32, size.1 as f32),
        1.0,
        Appearance::default(),
    );
    root.follow_look(look);
    let look = root.look(caps);
    (root, look)
}

fn highlight_look(appearance: &Appearance, caps: &Caps) -> Look {
    let tokens = tokens(appearance, caps);
    let accent = DeskPaint::Accent.color(&tokens);
    Look {
        radius: f64::from(Desk::CARD_RADIUS),
        background: Some(rgba(accent, 0.18)),
        shadows: Vec::new(),
        borders: vec![node_border(2.0, rgba(accent, 0.8))],
        blur: None,
    }
}

fn outline_look(appearance: &Appearance, caps: &Caps) -> Look {
    let tokens = tokens(appearance, caps);
    Look {
        radius: f64::from(Desk::CARD_RADIUS),
        background: Some(rgba(DeskPaint::Popup.color(&tokens), 0.25)),
        shadows: Vec::new(),
        borders: vec![node_border(
            1.0,
            rgba(DeskPaint::Outline.color(&tokens), 1.0),
        )],
        blur: None,
    }
}

fn pill_look(radius: f64) -> impl Fn(&Appearance, &Caps) -> Look {
    move |appearance, caps| {
        let tokens = tokens(appearance, caps);
        Look {
            radius,
            background: Some(rgba(DeskPaint::Popup.color(&tokens), 1.0)),
            shadows: Vec::new(),
            borders: Vec::new(),
            blur: None,
        }
    }
}

/// What the card draws.
#[derive(Clone, Debug, PartialEq)]
pub struct Face {
    pub layouts: Vec<Layout>,
    pub columns: usize,
    pub size: (f32, f32),
    /// The region the pointer or the keys are on (`0:1`: layout 0, tile 1).
    pub selected: Option<String>,
}

/// The card: a fill, and each layout as a miniature of its tiles.
#[derive(Clone, PartialEq)]
struct Picker {
    face: Face,
}

impl Component for Picker {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let face = &self.face;
        let mut tiles: Vec<Element> = Vec::new();
        for (li, layout) in face.layouts.iter().enumerate() {
            let origin_x = PAD + (li % face.columns) as f64 * STEP.0;
            let origin_y = PAD + (li / face.columns) as f64 * STEP.1;
            for (ti, tile) in layout.tiles.iter().enumerate() {
                let id = format!("{li}:{ti}");
                let chosen = face.selected.as_deref() == Some(id.as_str());
                let (background, edge) = if chosen {
                    (
                        DeskPaint::Accent.color(&tokens),
                        DeskPaint::Accent.color(&tokens),
                    )
                } else {
                    (
                        DeskPaint::Elevated.color(&tokens),
                        DeskPaint::Outline.color(&tokens),
                    )
                };
                let x = origin_x + tile.x * MINI.0 + 1.5;
                let y = origin_y + tile.y * MINI.1 + 1.5;
                let width = (tile.width * MINI.0 - 3.0).max(1.0);
                let height = (tile.height * MINI.1 - 3.0).max(1.0);
                tiles.push(
                    rect()
                        .key(id)
                        .position(Position::new_absolute().left(x as f32).top(y as f32))
                        .width(Size::px(width as f32))
                        .height(Size::px(height as f32))
                        .tw(&tokens, &[rounded_px(4.0), fill(background)])
                        .border(
                            Border::new()
                                .width(BorderWidth {
                                    top: 1.0,
                                    right: 1.0,
                                    bottom: 1.0,
                                    left: 1.0,
                                })
                                .alignment(BorderAlignment::Inner)
                                .fill(edge),
                        )
                        .into_element(),
                );
            }
        }
        rect()
            .width(Size::px(face.size.0))
            .height(Size::px(face.size.1))
            .tw(
                &tokens,
                &[
                    rounded_px(Desk::CARD_RADIUS),
                    fill(DeskPaint::Popup.color(&tokens)),
                ],
            )
            .children(tiles)
    }
}

/// One corner mark: two bars of the accent, an L.
#[derive(Clone, PartialEq)]
struct Mark {
    right: bool,
    bottom: bool,
}

impl Component for Mark {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let bar = |width: f32, height: f32, x: f32, y: f32| {
            rect()
                .position(Position::new_absolute().left(x).top(y))
                .width(Size::px(width))
                .height(Size::px(height))
                .tw(
                    &tokens,
                    &[
                        rounded_px(MARK_THICK / 2.0),
                        fill(DeskPaint::Accent.color(&tokens)),
                    ],
                )
                .into_element()
        };
        let across = bar(
            MARK,
            MARK_THICK,
            0.0,
            if self.bottom { MARK - MARK_THICK } else { 0.0 },
        );
        let down = bar(
            MARK_THICK,
            MARK,
            if self.right { MARK - MARK_THICK } else { 0.0 },
            0.0,
        );
        rect()
            .width(Size::px(MARK))
            .height(Size::px(MARK))
            .child(across)
            .child(down)
    }
}

/// The light bar that the card grows out of.
#[derive(Clone, PartialEq)]
struct LightBar {}

impl Component for LightBar {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        rect()
            .width(Size::px(BAR.0 as f32))
            .height(Size::px(BAR.1 as f32))
            .tw(
                &tokens,
                &[rounded_px(2.5), fill(DeskPaint::Muted.color(&tokens))],
            )
    }
}

/// What a person does at the card while it holds the keyboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    /// Tab, Right or Down.
    Next,
    /// Shift+Tab, Left or Up.
    Previous,
    /// Return.
    Choose,
    /// The pointer is on a tile.
    Hover,
    /// A click on a tile.
    Click,
}

/// The card's content when it takes the keyboard and the pointer: it tells what a key or the pointer meant before the root hears it.
struct Keyed {
    inner: EmbedContent,
    /// What the card says, with where the pointer was for a hover or a click.
    told: Rc<dyn Fn(Act, (f64, f64))>,
}

impl Content for Keyed {
    fn resize(&mut self, width: f64, height: f64, scale: f64, caps: &Caps) {
        self.inner.resize(width, height, scale, caps);
    }

    fn input(&mut self, input: &Input) {
        match input {
            Input::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } => match key.as_str() {
                "Right" | "Down" => (self.told)(Act::Next, (0.0, 0.0)),
                "Left" | "Up" | "ISO_Left_Tab" => (self.told)(Act::Previous, (0.0, 0.0)),
                "Tab" if modifiers.shift => (self.told)(Act::Previous, (0.0, 0.0)),
                "Tab" => (self.told)(Act::Next, (0.0, 0.0)),
                "Return" | "KP_Enter" => (self.told)(Act::Choose, (0.0, 0.0)),
                _ => {}
            },
            Input::PointerMove { x, y } | Input::PointerEnter { x, y } => {
                (self.told)(Act::Hover, (*x, *y))
            }
            Input::PointerButton {
                x,
                y,
                button: bingux_shell_host::Button::Left,
                pressed: false,
                ..
            } => (self.told)(Act::Click, (*x, *y)),
            _ => {}
        }
        self.inner.input(input);
    }

    fn tick(&mut self, now: Instant) {
        self.inner.tick(now);
    }

    fn next_frame_due(&self) -> Option<Instant> {
        self.inner.next_frame_due()
    }

    fn render(&mut self, frame: &mut Frame) -> Damage {
        self.inner.render(frame)
    }

    fn label(&self) -> String {
        self.inner.label()
    }

    fn motion_ended(&mut self, property: &str, completed: bool) {
        self.inner.motion_ended(property, completed);
    }

    fn attached(&mut self, attach: &Attach) {
        self.inner.attached(attach);
    }

    fn set_waker(&mut self, waker: Waker) {
        self.inner.set_waker(waker);
    }

    fn wants_keyboard(&self) -> bool {
        true
    }
}

/// A popup that fades and moves.
struct Piece {
    id: PopupId,
    rect: Rect,
    /// Whether it is on show (not fading out).
    shown: bool,
}

/// The card and its small bar.
struct Card {
    id: PopupId,
    face: Shared<Face>,
    origin: (f64, f64),
}

struct Pill {
    body: PopupId,
    bar: PopupId,
    open: bool,
}

/// The corner marks of one monitor.
struct Marks {
    ids: Vec<PopupId>,
    area: Rect,
    opacity: f64,
}

/// What is on screen.
#[derive(Default)]
struct Shown {
    marks: Option<Marks>,
    highlight: Option<Piece>,
    outlines: Vec<(PopupId, Rect)>,
    card: Option<Card>,
    pill: Option<Pill>,
}

/// Runs a piece of work after so many milliseconds.
pub type After = Rc<dyn Fn(u32, Box<dyn FnOnce()>)>;

/// The pieces of snap assist, opened and moved to match a [`Model`].
pub struct View {
    handle: Handle,
    caps: Rc<dyn Fn() -> Caps>,
    /// Runs `work` after `ms` milliseconds.
    after: After,
    /// What the card's keys and pointer meant.
    told: Rc<dyn Fn(Act, (f64, f64))>,
    /// A card that was closed by the compositor or by Escape.
    gone: Rc<dyn Fn()>,
    shown: RefCell<Shown>,
}

fn host_rect(rect: &Rect) -> bingux_shell_host::Rect {
    bingux_shell_host::Rect::new(rect.x, rect.y, rect.width, rect.height)
}

impl View {
    pub fn new(
        handle: Handle,
        caps: Rc<dyn Fn() -> Caps>,
        after: After,
        told: Rc<dyn Fn(Act, (f64, f64))>,
        gone: Rc<dyn Fn()>,
    ) -> Self {
        Self {
            handle,
            caps,
            after,
            told,
            gone,
            shown: RefCell::new(Shown::default()),
        }
    }

    /// Seconds of a motion: none when motion is reduced or the renderer is flat.
    fn seconds(&self, seconds: f64) -> f64 {
        let caps = (self.caps)();
        if caps.reduced_motion || !caps.program {
            0.0
        } else {
            seconds
        }
    }

    fn fade(&self, id: PopupId, to: f64, seconds: f64) {
        let seconds = self.seconds(seconds);
        if seconds == 0.0 {
            self.handle.set_popup_number(id, "opacity", to);
        } else {
            self.handle.animate_popup(
                id,
                Motion {
                    property: "opacity",
                    to,
                    seconds,
                    delay: 0.0,
                    curve: CURVE,
                },
            );
        }
    }

    fn slide(&self, id: PopupId, property: &'static str, to: f64, seconds: f64) {
        let seconds = self.seconds(seconds);
        if seconds == 0.0 {
            self.handle.set_popup_number(id, property, to);
        } else {
            self.handle.animate_popup(
                id,
                Motion {
                    property,
                    to,
                    seconds,
                    delay: 0.0,
                    curve: CURVE,
                },
            );
        }
    }

    /// Opens a card that is only its look, at `at`, transparent.
    fn open_look(
        &self,
        name: &str,
        at: &Rect,
        look: impl Fn(&Appearance, &Caps) -> Look + 'static,
    ) -> PopupId {
        let caps = (self.caps)();
        let (content, node) = looked(look, (at.width, at.height), &caps);
        let mut spec = PopupSpec::new(name, host_rect(at), (at.width, at.height));
        spec.rect = Some(host_rect(at));
        spec.free = true;
        spec.input = false;
        spec.keyboard = false;
        spec.close_on_escape = false;
        spec.look = node;
        let id = self.handle.open_popup(spec, Box::new(content));
        self.handle.set_popup_number(id, "opacity", 0.0);
        id
    }

    /// Closes a piece after its fade has played.
    fn close_later(&self, ids: Vec<PopupId>, ms: u32) {
        let handle = self.handle.clone();
        (self.after)(
            ms,
            Box::new(move || {
                for id in ids {
                    handle.close_popup(id);
                }
            }),
        );
    }

    /// Makes what is on screen match the model: the drag, the pointer, the keys.
    pub fn show(&self, model: &Model) {
        let mut shown = self.shown.borrow_mut();
        self.marks(&mut shown, model);
        self.highlight(&mut shown, model);
        self.outlines(&mut shown, model);
        self.card(&mut shown, model);
    }

    fn marks(&self, shown: &mut Shown, model: &Model) {
        let wanted = model
            .drag()
            .filter(|drag| model.dragging() && !drag.control)
            .map(|drag| drag.area);
        let target = model.guide_opacity();
        if let Some(marks) = shown.marks.take_if(|marks| wanted != Some(marks.area)) {
            for id in &marks.ids {
                self.fade(*id, 0.0, 0.16);
            }
            self.close_later(marks.ids, 200);
        }
        let Some(area) = wanted else {
            return;
        };
        let marks = shown.marks.get_or_insert_with(|| {
            let mut ids = Vec::with_capacity(4);
            for corner in 0..4 {
                let (right, bottom) = (corner % 2 == 1, corner >= 2);
                let x = if right {
                    area.x + area.width - f64::from(MARK) - MARK_INSET
                } else {
                    area.x + MARK_INSET
                };
                let y = if bottom {
                    area.y + area.height - f64::from(MARK) - MARK_INSET
                } else {
                    area.y + MARK_INSET
                };
                ids.push(self.open_mark(corner, (x, y), right, bottom));
            }
            Marks {
                ids,
                area,
                opacity: 0.0,
            }
        });
        if (marks.opacity - target).abs() > f64::EPSILON {
            marks.opacity = target;
            for id in &marks.ids {
                self.fade(*id, target, 0.16);
            }
        }
    }

    /// One corner mark: two bars of the accent, an L.
    fn open_mark(&self, corner: usize, at: (f64, f64), right: bool, bottom: bool) -> PopupId {
        let caps = (self.caps)();
        let size = (f64::from(MARK), f64::from(MARK));
        let flat = !caps.program;
        let mut root = EmbedContent::new(
            move || scoped(Mark { right, bottom }, flat),
            (MARK, MARK),
            1.0,
            Appearance::default(),
        );
        let look = root.look(&caps);
        let rect_ = Rect::new(at.0, at.1, size.0, size.1);
        let mut spec = PopupSpec::new(
            &format!("bingux-snap-mark-{corner}"),
            host_rect(&rect_),
            size,
        );
        spec.rect = Some(host_rect(&rect_));
        spec.free = true;
        spec.input = false;
        spec.keyboard = false;
        spec.close_on_escape = false;
        spec.look = look;
        let id = self.handle.open_popup(spec, Box::new(root));
        self.handle.set_popup_number(id, "opacity", 0.0);
        id
    }

    fn highlight(&self, shown: &mut Shown, model: &Model) {
        let target = model.selected().map(|region| region.target);
        match (shown.highlight.as_mut(), target) {
            (None, Some(at)) => {
                let id = self.open_look("bingux-snap-highlight", &at, highlight_look);
                self.fade(id, 1.0, 0.16);
                shown.highlight = Some(Piece {
                    id,
                    rect: at,
                    shown: true,
                });
            }
            (Some(piece), Some(at)) => {
                if !piece.shown {
                    // It faded out where it was; it comes back at once in its new place.
                    self.handle.resize_popup(piece.id, (at.width, at.height));
                    self.handle.set_popup_number(piece.id, "x", at.x);
                    self.handle.set_popup_number(piece.id, "y", at.y);
                    self.fade(piece.id, 1.0, 0.16);
                    piece.shown = true;
                } else if piece.rect != at {
                    // One motion for all four edges: they share a clock.
                    for (property, to) in [
                        ("x", at.x),
                        ("y", at.y),
                        ("width", at.width),
                        ("height", at.height),
                    ] {
                        self.slide(piece.id, property, to, 0.22);
                    }
                }
                piece.rect = at;
            }
            (Some(piece), None) => {
                if piece.shown {
                    self.fade(piece.id, 0.0, 0.12);
                    piece.shown = false;
                }
            }
            (None, None) => {}
        }
        // The drag is over: what is left fades and goes.
        if model.drag().is_none()
            && model.keyboard().is_none()
            && let Some(piece) = shown.highlight.take()
        {
            if piece.shown {
                self.fade(piece.id, 0.0, 0.12);
            }
            self.close_later(vec![piece.id], 160);
        }
    }

    fn outlines(&self, shown: &mut Shown, model: &Model) {
        let wanted = model.outlines();
        let current: Vec<Rect> = shown.outlines.iter().map(|(_, rect)| *rect).collect();
        if current == wanted {
            return;
        }
        let gone: Vec<PopupId> = shown.outlines.drain(..).map(|(id, _)| id).collect();
        for id in &gone {
            self.fade(*id, 0.0, 0.16);
        }
        if !gone.is_empty() {
            self.close_later(gone, 200);
        }
        for at in wanted {
            let id = self.open_look("bingux-snap-outline", &at, outline_look);
            self.fade(id, 1.0, 0.16);
            shown.outlines.push((id, at));
        }
    }

    fn card(&self, shown: &mut Shown, model: &Model) {
        let drag_or_keys = model
            .drag()
            .map(|drag| (drag.monitor, drag.area))
            .or_else(|| model.keyboard().map(|k| (k.monitor, k.area)));
        // The card and its bar are up while the drag or the keys want them; the bar alone until the picker opens.
        let up = model.card_up();
        if !up {
            if let Some(card) = shown.card.take() {
                self.handle.close_popup(card.id);
            }
            if let Some(pill) = shown.pill.take() {
                self.fade(pill.body, 0.0, 0.13);
                self.fade(pill.bar, 0.0, 0.13);
                self.close_later(vec![pill.body, pill.bar], 160);
            }
            return;
        }
        let Some((monitor, area)) = drag_or_keys else {
            return;
        };
        let (width, height) = model.picker_size(&area);
        let origin = model.picker_origin(&monitor, &area);
        let open = model.picker_open();
        let keyboard = model.keyboard().is_some();
        // The bar, from the start of the drag.
        let centre = area.x + area.width / 2.0;
        if shown.pill.is_none() && !keyboard {
            let body_rect = Rect::new(centre - BAR.0 / 2.0, origin.1, BAR.0, BAR.1);
            let body = self.open_look("bingux-snap-pill", &body_rect, pill_look(BAR.1 / 2.0));
            self.fade(body, 1.0, 0.0);
            let bar = self.open_bar(&Rect::new(centre - BAR.0 / 2.0, origin.1, BAR.0, BAR.1));
            self.fade(bar, 1.0, 0.0);
            shown.pill = Some(Pill {
                body,
                bar,
                open: false,
            });
        }
        if let Some(pill) = shown.pill.as_mut()
            && (pill.open != open || keyboard)
        {
            pill.open = open;
            let seconds = if open { 0.17 } else { 0.13 };
            let (to, opacity) = if open { (PILL_OPEN, 0.0) } else { (BAR, 1.0) };
            self.slide(pill.body, "width", to.0, seconds);
            self.slide(pill.body, "height", to.1, seconds);
            self.slide(pill.body, "x", centre - to.0 / 2.0, seconds);
            self.slide(pill.body, "corner_radius", to.1 / 2.0, seconds);
            self.fade(pill.body, opacity, seconds);
            // The light bar goes in the first fifth of the reveal.
            self.fade(
                pill.bar,
                opacity,
                if open { seconds / 5.0 } else { seconds },
            );
        }
        // The card, once the picker opens.
        let selected = model.selected().map(|region| region.id);
        if !open {
            if let Some(card) = shown.card.take() {
                self.handle.close_popup(card.id);
            }
            return;
        }
        let face = Face {
            layouts: model.layouts().to_vec(),
            columns: model.columns(&area),
            size: (width as f32, height as f32),
            selected,
        };
        match shown.card.as_ref() {
            Some(card) => {
                if card.face.get() != face {
                    card.face.set(face);
                }
            }
            None => {
                let (id, shared) = self.open_card(&face, origin, keyboard);
                shown.card = Some(Card {
                    id,
                    face: shared,
                    origin,
                });
            }
        }
    }

    fn open_bar(&self, at: &Rect) -> PopupId {
        let caps = (self.caps)();
        let flat = !caps.program;
        let mut root = EmbedContent::new(
            move || scoped(LightBar {}, flat),
            (BAR.0 as f32, BAR.1 as f32),
            1.0,
            Appearance::default(),
        );
        let look = root.look(&caps);
        let mut spec = PopupSpec::new("bingux-snap-bar", host_rect(at), (at.width, at.height));
        spec.rect = Some(host_rect(at));
        spec.free = true;
        spec.input = false;
        spec.keyboard = false;
        spec.close_on_escape = false;
        spec.look = look;
        self.handle.open_popup(spec, Box::new(root))
    }

    fn open_card(
        &self,
        face: &Face,
        origin: (f64, f64),
        keyboard: bool,
    ) -> (PopupId, Shared<Face>) {
        let caps = (self.caps)();
        let at = Rect::new(
            origin.0,
            origin.1,
            f64::from(face.size.0),
            f64::from(face.size.1),
        );
        let shared = Shared::new(face.clone());
        let read = shared.clone();
        let flat = !caps.program;
        let mut root = EmbedContent::new(
            move || {
                scoped(
                    Picker {
                        face: read.use_value(),
                    },
                    flat,
                )
            },
            face.size,
            1.0,
            Appearance::default(),
        );
        root.follow_look(|appearance, caps| {
            chrome_look(&PopupChrome::of(&tokens(appearance, caps)))
        });
        let look = root.look(&caps);
        let mut spec = PopupSpec::new("bingux-snap-picker", host_rect(&at), (at.width, at.height));
        spec.rect = Some(host_rect(&at));
        spec.look = look;
        spec.zoom_from = Some(0.96);
        spec.motion = if caps.reduced_motion || flat {
            None
        } else {
            Some(PopupMotion {
                seconds: 0.17,
                curve: CURVE,
                slide: 0.0,
                close: Some((0.13, CURVE)),
            })
        };
        if keyboard {
            // A menu: it takes the keyboard and a click beside it ends the choice.
            spec.keyboard = true;
            spec.close_on_escape = true;
            let gone = Rc::clone(&self.gone);
            spec.hooks.on_close = Some(Rc::new(move || gone()));
        } else {
            spec.free = true;
            spec.input = false;
            spec.keyboard = false;
            spec.close_on_escape = false;
        }
        let content: Box<dyn Content> = if keyboard {
            Box::new(Keyed {
                inner: root,
                told: Rc::clone(&self.told),
            })
        } else {
            Box::new(root)
        };
        (self.handle.open_popup(spec, content), shared)
    }

    /// Takes everything down at once (the plugin stops).
    pub fn clear(&self) {
        let mut shown = self.shown.borrow_mut();
        let mut ids = Vec::new();
        if let Some(marks) = shown.marks.take() {
            ids.extend(marks.ids);
        }
        if let Some(piece) = shown.highlight.take() {
            ids.push(piece.id);
        }
        ids.extend(shown.outlines.drain(..).map(|(id, _)| id));
        if let Some(card) = shown.card.take() {
            ids.push(card.id);
        }
        if let Some(pill) = shown.pill.take() {
            ids.extend([pill.body, pill.bar]);
        }
        for id in ids {
            self.handle.close_popup(id);
        }
    }

    /// Where the card is, for the pointer's place on it.
    pub fn card_origin(&self) -> Option<(f64, f64)> {
        self.shown.borrow().card.as_ref().map(|card| card.origin)
    }
}

/// `component` in the desktop's scope: the tokens its pieces read, in the palette the renderer allows.
fn scoped(component: impl Component + 'static, flat: bool) -> Element {
    if flat {
        flat_desktop_scope(component).into_element()
    } else {
        desktop_scope(component).into_element()
    }
}
