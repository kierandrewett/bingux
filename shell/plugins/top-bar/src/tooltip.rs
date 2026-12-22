//! The tooltip card: the bubble [`Tips`] asks for, shown as a free card that takes no pointer.
//!
//! The bar is 32 px tall, so a bubble cannot live in its buffer. It is a card of its own on the overlay band, as tight to the
//! bubble as the bubble's own measure says, 8 px under its control and kept 8 px inside the output.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use bingux_shell_host::embed::EmbedContent;
use bingux_shell_host::{
    Caps, Content, Cursor, Damage, Frame, Input, Look, PopupId, PopupSpec, Rect, Waker,
};
use bingux_ui::desktop::{AnchorRect, desktop_scope, tooltip_bubble};
use bingux_ui::embed::Appearance;
use bingux_ui::embed::view::WritableUtils;
use bingux_ui::embed::view::*;
use gnoblin::{Host, LogLevel};

use crate::model::{Model, TipView};
use crate::popups::Place;
use crate::tips::{Change, Tips};
use crate::ui::Slot;
use bingux_shell_panes::ui::Tip;

/// How long the bubble takes to fade out before its card is taken away (`Theme.tooltipMotion`).
const FADE_OUT: Duration = Duration::from_millis(160);
/// What the card is before the bubble has said how big it is.
const FIRST_SIZE: (f64, f64) = (320.0, 96.0);

struct State {
    tips: Tips,
    place: Option<Place>,
    card: Option<PopupId>,
    /// Where the bubble hangs from, in the output's coordinates.
    anchor: AnchorRect,
    /// Whether the bubble goes over its control (a row of a list) rather than under it.
    above: bool,
    /// The bubble's size as it last measured itself.
    size: (f32, f32),
    /// Counts hides, so a card that came back is not closed by the fade of the one before.
    generation: u64,
    /// The wake already asked of the timer.
    armed: Option<Instant>,
}

/// Drives the tooltip card from hover events.
#[derive(Clone)]
pub struct Tooltips {
    host: Host,
    model: Model,
    inner: Rc<RefCell<State>>,
}

impl Tooltips {
    pub fn new(host: Host, model: Model) -> Self {
        Self {
            host,
            model,
            inner: Rc::new(RefCell::new(State {
                tips: Tips::new(),
                place: None,
                card: None,
                anchor: AnchorRect::default(),
                size: (0.0, 0.0),
                above: false,
                generation: 0,
                armed: None,
            })),
        }
    }

    /// Says where the bar is (each time its surface is made).
    pub fn place(&self, place: Place) {
        self.inner.borrow_mut().place = Some(place);
    }

    /// The pointer came to `slot`'s control at `anchor`, or its words changed.
    pub fn request(&self, slot: Slot, anchor: AnchorRect, tip: Tip) {
        let changes = self
            .inner
            .borrow_mut()
            .tips
            .request(slot, anchor, tip, Instant::now());
        self.apply(changes);
    }

    /// The pointer left `slot`'s control.
    pub fn release(&self, slot: Slot) {
        let changes = self.inner.borrow_mut().tips.release(slot, Instant::now());
        self.apply(changes);
    }

    /// A popup opened: no tooltip stays.
    pub fn clear(&self) {
        let changes = self.inner.borrow_mut().tips.clear(Instant::now());
        self.apply(changes);
    }

    /// The control whose tooltip is on show or waiting.
    pub fn watching(&self) -> Option<Slot> {
        self.inner.borrow().tips.wanted_source()
    }

    /// Whether a tooltip is on show or waiting.
    pub fn busy(&self) -> bool {
        let state = self.inner.borrow();
        state.tips.is_shown() || state.tips.next_wake().is_some()
    }

    fn tick(&self) {
        self.inner.borrow_mut().armed = None;
        let changes = self.inner.borrow_mut().tips.tick(Instant::now());
        self.apply(changes);
    }

    fn apply(&self, changes: Vec<Change>) {
        for change in changes {
            match change {
                Change::Show { anchor, tip } => self.show(anchor, tip),
                Change::Update { anchor, tip } => self.update(anchor, tip),
                Change::Hide => self.hide(),
            }
        }
        self.arm();
    }

    /// Arms the timer for the tooltip that is due, once.
    fn arm(&self) {
        let due = {
            let mut state = self.inner.borrow_mut();
            let Some(due) = state.tips.next_wake() else {
                return;
            };
            if state.armed.is_some_and(|armed| armed <= due) {
                return;
            }
            state.armed = Some(due);
            due
        };
        let wait = due.saturating_duration_since(Instant::now());
        let again = self.clone();
        if let Err(error) = self.host.after(
            u32::try_from(wait.as_millis())
                .unwrap_or(u32::MAX)
                .saturating_add(1),
            move |_| again.tick(),
        ) {
            self.host.log_at(
                LogLevel::Warn,
                &format!("top-bar: the tooltip timer could not be armed: {error}"),
            );
        }
    }

    fn show(&self, anchor: AnchorRect, tip: Tip) {
        let above = tip.above;
        let mut shown = self.model.tip;
        shown.set(TipView { tip, shown: true });
        let mut state = self.inner.borrow_mut();
        state.generation += 1;
        state.anchor = anchor;
        state.above = above;
        if state.card.is_some() {
            drop(state);
            self.reposition();
            return;
        }
        let Some(place) = state.place.clone() else {
            return;
        };
        let size = if state.size.0 > 0.0 {
            (f64::from(state.size.0), f64::from(state.size.1))
        } else {
            FIRST_SIZE
        };
        let at = position(
            &place.output_rect(),
            anchor,
            (size.0 as f32, size.1 as f32),
            above,
        );
        let mut spec = PopupSpec::new("bingux-bar-tooltip", Rect::new(at.0, at.1, 0.0, 0.0), size);
        spec.rect = Some(Rect::new(at.0, at.1, size.0, size.1));
        spec.free = true;
        spec.input = false;
        spec.keyboard = false;
        spec.close_on_escape = false;
        spec.look = Look::default();
        let measured = Rc::new(Cell::new((0.0f32, 0.0f32)));
        let content = Measured {
            inner: bubble_content(self.model, Rc::clone(&measured)),
            measured,
            reported: (0.0, 0.0),
            on_size: Box::new({
                let this = self.clone();
                move |size| this.measured(size)
            }),
        };
        state.card = Some(place.handle.open_popup(spec, Box::new(content)));
    }

    fn update(&self, anchor: AnchorRect, tip: Tip) {
        let above = tip.above;
        let mut shown = self.model.tip;
        shown.set(TipView { tip, shown: true });
        let mut state = self.inner.borrow_mut();
        state.anchor = anchor;
        state.above = above;
        drop(state);
        self.reposition();
    }

    fn hide(&self) {
        let mut shown = self.model.tip;
        let mut view = shown.peek().clone();
        view.shown = false;
        shown.set(view);
        let generation = {
            let mut state = self.inner.borrow_mut();
            state.generation += 1;
            state.generation
        };
        let this = self.clone();
        let _ = self
            .host
            .after(FADE_OUT.as_millis() as u32, move |_| this.close(generation));
    }

    fn close(&self, generation: u64) {
        let mut state = self.inner.borrow_mut();
        if state.generation != generation {
            return;
        }
        if let (Some(card), Some(place)) = (state.card.take(), state.place.as_ref()) {
            place.handle.close_popup(card);
        }
    }

    /// The bubble measured itself: the card becomes that size and goes where the bubble hangs.
    fn measured(&self, size: (f32, f32)) {
        self.inner.borrow_mut().size = size;
        self.reposition();
    }

    fn reposition(&self) {
        let state = self.inner.borrow();
        let (Some(card), Some(place)) = (state.card, state.place.as_ref()) else {
            return;
        };
        let size = if state.size.0 > 0.0 {
            state.size
        } else {
            (FIRST_SIZE.0 as f32, FIRST_SIZE.1 as f32)
        };
        let at = position(&place.output_rect(), state.anchor, size, state.above);
        place
            .handle
            .resize_popup(card, (f64::from(size.0), f64::from(size.1)));
        place.handle.set_popup_number(card, "x", at.0);
        place.handle.set_popup_number(card, "y", at.1);
    }
}

/// Where the card's top left goes, in global logical pixels (`BarTooltip.qml`: centred, 8 px under, kept 8 px inside), or over
/// the control when `above`.
pub fn position(output: &Rect, anchor: AnchorRect, bubble: (f32, f32), above: bool) -> (f64, f64) {
    let surface = (output.width as f32, output.height as f32);
    let (x, y) = if above {
        anchor.tooltip_position_above(bubble, surface)
    } else {
        anchor.tooltip_position(bubble, surface)
    };
    (output.x + f64::from(x), output.y + f64::from(y))
}

/// The bubble's own root, reporting the size its tree turned out.
fn bubble_content(model: Model, measured: Rc<Cell<(f32, f32)>>) -> EmbedContent {
    EmbedContent::new(
        move || {
            let view = model.tip.read().clone();
            let measured = Rc::clone(&measured);
            desktop_scope(
                rect()
                    .on_sized(move |event: Event<SizedEventData>| {
                        measured.set((event.area.width(), event.area.height()));
                    })
                    .child({
                        let bubble = tooltip_bubble(view.tip.text)
                            .supporting(view.tip.supporting)
                            .details(view.tip.details)
                            .shown(view.shown);
                        match view.tip.max_width {
                            Some(width) => bubble.max_width_px(width),
                            None => bubble,
                        }
                    }),
            )
        },
        (FIRST_SIZE.0 as f32, FIRST_SIZE.1 as f32),
        1.0,
        Appearance::default(),
    )
}

/// A content that reports how big its bubble turned out each time it paints.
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

    fn wants_keyboard(&self) -> bool {
        self.inner.wants_keyboard()
    }
}
