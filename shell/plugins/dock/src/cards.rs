//! The dock's free cards: the tooltip, the icon that follows a drag out of the dock, and the icon that grows where an app starts.
//!
//! Each is a card of the host's with no catcher round it and no pointer input (`PopupSpec::free`, `input: false`): it floats over
//! the shell and the pointer goes through it. A card draws one small root, whose state the dock sets.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use bingux_shell_host::embed::EmbedContent;
use bingux_shell_host::{
    Caps, Content, Cursor, Damage, Frame, Handle, Input, Look, PopupId, PopupSpec, Rect, Waker,
};
use bingux_ui::app_icon::app_icon;
use bingux_ui::desktop::{desktop_scope, tooltip_bubble};
use bingux_ui::embed::Appearance;
use bingux_ui::embed::view::WritableUtils;
use bingux_ui::embed::view::*;
use bingux_ui::style::IconSize;

/// How long the tooltip's bubble takes to fade out before its card is taken away (`Theme.tooltipMotion`).
pub const TOOLTIP_FADE: Duration = Duration::from_millis(160);
/// The room the tooltip keeps from the output's edges and the gap between it and the dock (`DockTooltip.qml:33-34`).
const EDGE: f64 = 8.0;
const GAP: f64 = 4.0;
/// What the card is before the bubble has said how big it is.
const FIRST: (f64, f64) = (320.0, 64.0);

/// What the tooltip's root draws.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TipState {
    pub text: String,
    pub shown: bool,
}

/// A content that reports how big its tree turned out each time it paints.
struct Measured {
    inner: EmbedContent,
    measured: Rc<Cell<(f32, f32)>>,
    reported: (f32, f32),
    on_size: Box<dyn Fn((f32, f32))>,
}

impl Content for Measured {
    fn resize(&mut self, width: f64, height: f64, scale: f64, caps: &Caps) {
        self.inner.resize(width, height, scale, caps);
    }

    fn input(&mut self, input: &Input) {
        self.inner.input(input);
    }

    fn tick(&mut self, now: Instant) {
        self.inner.tick(now);
    }

    fn next_frame_due(&self) -> Option<Instant> {
        self.inner.next_frame_due()
    }

    fn render(&mut self, frame: &mut Frame) -> Damage {
        let damage = self.inner.render(frame);
        let measured = self.measured.get();
        if measured.0 > 0.0
            && ((measured.0 - self.reported.0).abs() > 0.5
                || (measured.1 - self.reported.1).abs() > 0.5)
        {
            self.reported = measured;
            (self.on_size)(measured);
        }
        damage
    }

    fn cursor(&self) -> Cursor {
        self.inner.cursor()
    }

    fn label(&self) -> String {
        self.inner.label()
    }

    fn motion_ended(&mut self, property: &str, completed: bool) {
        self.inner.motion_ended(property, completed);
    }

    fn set_waker(&mut self, waker: Waker) {
        self.inner.set_waker(waker);
    }
}

/// Where the tooltip's card goes, in global logical pixels (`DockTooltip.qml:26-38`): centred over the tile, 4 px over the dock's top
/// edge, and kept 8 px inside the output.
pub fn tooltip_place(
    output: Rect,
    centre: f64,
    surface_top: f64,
    bubble: (f64, f64),
) -> (f64, f64) {
    let from_bottom = output.y + output.height - surface_top;
    let bottom = EDGE.max((from_bottom + GAP).min(output.height - bubble.1 - EDGE));
    let left = EDGE.max((centre - output.x - bubble.0 / 2.0).min(output.width - bubble.0 - EDGE));
    (
        output.x + left,
        output.y + output.height - bottom - bubble.1,
    )
}

/// The tooltip card.
pub struct Tooltip {
    handle: Handle,
    state: State<TipState>,
    output: Cell<Rect>,
    card: RefCell<Option<PopupId>>,
    size: Cell<(f64, f64)>,
    /// Where the bubble hangs: the tile's centre and the dock's top edge.
    anchor: Cell<(f64, f64)>,
    generation: Cell<u64>,
}

impl Tooltip {
    pub fn new(handle: Handle, output: Rect) -> Rc<Self> {
        Rc::new(Self {
            handle,
            state: State::create_global(TipState::default()),
            output: Cell::new(output),
            card: RefCell::new(None),
            size: Cell::new((0.0, 0.0)),
            anchor: Cell::new((0.0, 0.0)),
            generation: Cell::new(0),
        })
    }

    /// The output changed size or place.
    pub fn set_output(&self, output: Rect) {
        self.output.set(output);
    }

    fn size_now(&self) -> (f64, f64) {
        let size = self.size.get();
        if size.0 > 0.0 { size } else { FIRST }
    }

    fn place(&self) -> Rect {
        let (centre, top) = self.anchor.get();
        let size = self.size_now();
        let at = tooltip_place(self.output.get(), centre, top, size);
        Rect::new(at.0, at.1, size.0, size.1)
    }

    /// Shows `text` over the tile centred at `centre`, under which the dock's top is at `surface_top`; or moves a bubble that is up.
    pub fn show(self: &Rc<Self>, text: &str, centre: f64, surface_top: f64) {
        self.anchor.set((centre, surface_top));
        self.generation.set(self.generation.get() + 1);
        let mut state = self.state;
        state.set(TipState {
            text: text.to_owned(),
            shown: true,
        });
        if self.card.borrow().is_some() {
            self.reposition();
            return;
        }
        let rect = self.place();
        let mut spec = PopupSpec::new(
            "bingux-dock-tooltip",
            Rect::new(rect.x, rect.y, 0.0, 0.0),
            (rect.width, rect.height),
        );
        spec.rect = Some(rect);
        spec.free = true;
        spec.input = false;
        spec.keyboard = false;
        spec.close_on_escape = false;
        spec.look = Look::default();
        let measured = Rc::new(Cell::new((0.0f32, 0.0f32)));
        let content = Measured {
            inner: bubble(self.state, Rc::clone(&measured)),
            measured,
            reported: (0.0, 0.0),
            on_size: Box::new({
                let this = Rc::clone(self);
                move |size| {
                    this.size.set((f64::from(size.0), f64::from(size.1)));
                    this.reposition();
                }
            }),
        };
        *self.card.borrow_mut() = Some(self.handle.open_popup(spec, Box::new(content)));
    }

    fn reposition(&self) {
        let Some(card) = *self.card.borrow() else {
            return;
        };
        let rect = self.place();
        self.handle.resize_popup(card, (rect.width, rect.height));
        self.handle.set_popup_number(card, "x", rect.x);
        self.handle.set_popup_number(card, "y", rect.y);
    }

    /// Fades the bubble out; the card goes once it has faded. The returned generation is what [`close`](Self::close) checks, so a
    /// card that came back is not closed by the fade of the one before.
    pub fn hide(&self) -> u64 {
        let mut state = self.state;
        let mut view = state.peek().clone();
        view.shown = false;
        state.set(view);
        self.generation.set(self.generation.get() + 1);
        self.generation.get()
    }

    pub fn close(&self, generation: u64) {
        if self.generation.get() != generation {
            return;
        }
        if let Some(card) = self.card.borrow_mut().take() {
            self.handle.close_popup(card);
        }
    }

    pub fn is_open(&self) -> bool {
        self.card.borrow().is_some()
    }
}

fn bubble(state: State<TipState>, measured: Rc<Cell<(f32, f32)>>) -> EmbedContent {
    EmbedContent::new(
        move || {
            let view = state.read().clone();
            let measured = Rc::clone(&measured);
            desktop_scope(
                rect()
                    .on_sized(move |event: Event<SizedEventData>| {
                        measured.set((event.area.width(), event.area.height()));
                    })
                    .child(tooltip_bubble(view.text).shown(view.shown)),
            )
        },
        (FIRST.0 as f32, FIRST.1 as f32),
        1.0,
        Appearance::default(),
    )
}

/// What the drag's icon draws.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct IconState {
    pub icon: String,
}

/// The icon of a dragged app that follows the pointer out of the dock.
pub struct DragIcon {
    handle: Handle,
    state: State<IconState>,
    card: RefCell<Option<PopupId>>,
    size: Cell<f64>,
}

impl DragIcon {
    pub fn new(handle: Handle) -> Rc<Self> {
        Rc::new(Self {
            handle,
            state: State::create_global(IconState::default()),
            card: RefCell::new(None),
            size: Cell::new(0.0),
        })
    }

    /// Shows the icon `icon` with its centre at `centre`, `opacity` strong, `size` big (the dock's icon, scaled by 1.08).
    pub fn show(&self, icon: &str, centre: (f64, f64), size: f64, opacity: f64) {
        let mut state = self.state;
        if state.peek().icon != icon {
            state.set(IconState {
                icon: icon.to_owned(),
            });
        }
        let at = Rect::new(centre.0 - size / 2.0, centre.1 - size / 2.0, size, size);
        let card = *self.card.borrow();
        match card {
            Some(card) => {
                if (self.size.get() - size).abs() > 0.5 {
                    self.handle.resize_popup(card, (size, size));
                }
                self.handle.set_popup_number(card, "x", at.x);
                self.handle.set_popup_number(card, "y", at.y);
                self.handle.set_popup_number(card, "opacity", opacity);
            }
            None => {
                let mut spec = PopupSpec::new(
                    "bingux-dock-drag",
                    Rect::new(at.x, at.y, 0.0, 0.0),
                    (size, size),
                );
                spec.rect = Some(at);
                spec.free = true;
                spec.input = false;
                spec.keyboard = false;
                spec.close_on_escape = false;
                spec.look = Look::default();
                let state = self.state;
                let content = EmbedContent::new(
                    move || {
                        let view = state.read().clone();
                        desktop_scope(app_icon(view.icon, IconSize::App).edge(size as f32))
                    },
                    (size as f32, size as f32),
                    1.0,
                    Appearance::default(),
                );
                let id = self.handle.open_popup(spec, Box::new(content));
                self.handle.set_popup_number(id, "opacity", opacity);
                *self.card.borrow_mut() = Some(id);
            }
        }
        self.size.set(size);
    }

    pub fn hide(&self) {
        if let Some(card) = self.card.borrow_mut().take() {
            self.handle.close_popup(card);
        }
    }
}

/// How long an icon takes to grow and fade where an app starts (`SearchLaunchEffect.qml:63-82`).
pub const GROWTH: Duration = Duration::from_millis(260);
/// How many times bigger it grows.
const GROWTH_SCALE: f64 = 4.0;

/// The icon that grows from the bottom centre of a tile and fades, as the card of a launch.
struct Growth {
    inner: EmbedContent,
    progress: State<f32>,
    started: Option<Instant>,
}

impl Content for Growth {
    fn resize(&mut self, width: f64, height: f64, scale: f64, caps: &Caps) {
        self.inner.resize(width, height, scale, caps);
    }

    fn input(&mut self, _: &Input) {}

    fn tick(&mut self, now: Instant) {
        let started = *self.started.get_or_insert(now);
        let elapsed = now.saturating_duration_since(started).as_secs_f64() / GROWTH.as_secs_f64();
        let mut progress = self.progress;
        progress.set(bingux_shell_host::Curve::OutCubic.value(elapsed.min(1.0)) as f32);
        self.inner.tick(now);
    }

    fn next_frame_due(&self) -> Option<Instant> {
        let now = Instant::now();
        match self.started {
            None => Some(now),
            Some(started) if now.saturating_duration_since(started) < GROWTH => {
                Some(now + Duration::from_millis(16))
            }
            Some(_) => self.inner.next_frame_due(),
        }
    }

    fn render(&mut self, frame: &mut Frame) -> Damage {
        self.inner.render(frame)
    }

    fn set_waker(&mut self, waker: Waker) {
        self.inner.set_waker(waker);
    }
}

/// Opens the card of a launch: the icon, at `icon_size`, grows from the bottom centre of `tile` (the icon's box) four times over
/// 260 ms and fades. The card closes itself once it is done.
pub fn launch_growth(
    handle: &Handle,
    host: &gnoblin::Host,
    icon: &str,
    tile_centre: f64,
    tile_bottom: f64,
    icon_size: f64,
) {
    let side = icon_size * GROWTH_SCALE;
    let at = Rect::new(tile_centre - side / 2.0, tile_bottom - side, side, side);
    let mut spec = PopupSpec::new(
        "bingux-dock-launch",
        Rect::new(at.x, at.y, 0.0, 0.0),
        (side, side),
    );
    spec.rect = Some(at);
    spec.free = true;
    spec.input = false;
    spec.keyboard = false;
    spec.close_on_escape = false;
    spec.look = Look::default();
    let progress = State::create_global(0.0f32);
    let name = icon.to_owned();
    let inner = EmbedContent::new(
        move || {
            let p = *progress.read();
            let scale = 1.0 + (GROWTH_SCALE as f32 - 1.0) * p;
            let k = scale / GROWTH_SCALE as f32;
            let side = side as f32;
            // The big picture is scaled down about its middle; it is put lower so that its bottom stays where the icon's was.
            desktop_scope(
                rect().width(Size::px(side)).height(Size::px(side)).child(
                    rect()
                        .position(
                            Position::new_absolute()
                                .left(0.0)
                                .top(side / 2.0 * (1.0 - k)),
                        )
                        .width(Size::px(side))
                        .height(Size::px(side))
                        .opacity(1.0 - p)
                        .scale(k)
                        .child(app_icon(name.clone(), IconSize::AppLarge).edge(side)),
                ),
            )
        },
        (side as f32, side as f32),
        1.0,
        Appearance::default(),
    );
    let content = Growth {
        inner,
        progress,
        started: None,
    };
    let id = handle.open_popup(spec, Box::new(content));
    let handle = handle.clone();
    let _ = host.after(
        u32::try_from(GROWTH.as_millis() + 60).unwrap_or(400),
        move |_| handle.close_popup(id),
    );
}
