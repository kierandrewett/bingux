//! The tooltip card: the bubble [`Tips`] asks for, shown as a free card that takes no pointer.
//!
//! A surface is not tall enough for a bubble to live in its buffer (the bar is 32 px tall), and a panel's edge would cut it. It is a
//! card of its own on the overlay band, as tight to the bubble as the bubble's own measure says, 8 px under its control and kept
//! 8 px inside the output. The top bar and the sidebar each drive one with the names they give their controls.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

use bingux_shell_host::Say;
use bingux_shell_host::tooltip::{FADE_OUT, FIRST_SIZE, Placement, TooltipCard, hang};
use bingux_shell_host::{Handle, Rect};
use bingux_ui::desktop::AnchorRect;
use gnoblin::{Host, LogLevel};

use crate::tips::{Change, Tips};
use crate::ui::Tip;

/// Where the surface a tooltip hangs from is, for placing its card.
#[derive(Clone)]
pub struct Place {
    pub handle: Handle,
    /// The output's connector.
    pub connector: String,
    /// The output's rectangle in global logical pixels when the surface was made.
    pub output: Rect,
}

impl Place {
    /// The output's rectangle now: a mode or scale change moves the edges the cards keep inside.
    pub fn output_rect(&self) -> Rect {
        self.handle
            .output(&self.connector)
            .map_or(self.output, |output| {
                Rect::new(output.x, output.y, output.width, output.height)
            })
    }
}

struct Inner<Source> {
    tips: Tips<Source>,
    place: Option<Place>,
    card: TooltipCard,
    /// The wake already asked of the timer.
    armed: Option<Instant>,
}

/// Drives the tooltip card from hover events. `Source` names a control.
pub struct Tooltips<Source> {
    host: Host,
    /// The plugin's name, for its log lines.
    owner: &'static str,
    inner: Rc<RefCell<Inner<Source>>>,
}

impl<Source> Clone for Tooltips<Source> {
    fn clone(&self) -> Self {
        Self {
            host: self.host.clone(),
            owner: self.owner,
            inner: Rc::clone(&self.inner),
        }
    }
}

impl<Source: Clone + PartialEq + 'static> Tooltips<Source> {
    /// A card driver for the plugin `owner`.
    pub fn new(host: Host, owner: &'static str) -> Self {
        Self {
            host,
            owner,
            inner: Rc::new(RefCell::new(Inner {
                tips: Tips::new(),
                place: None,
                card: TooltipCard::new("bingux-bar-tooltip", FIRST_SIZE),
                armed: None,
            })),
        }
    }

    /// Says where the surface is (each time it is made).
    pub fn place(&self, place: Place) {
        self.inner.borrow_mut().place = Some(place);
    }

    /// The pointer came to `source`'s control at `anchor`, or its words changed.
    pub fn request(&self, source: Source, anchor: AnchorRect, tip: Tip) {
        let changes = self
            .inner
            .borrow_mut()
            .tips
            .request(source, anchor, tip, Instant::now());
        self.apply(changes);
    }

    /// The pointer left `source`'s control.
    pub fn release(&self, source: Source) {
        let changes = self.inner.borrow_mut().tips.release(source, Instant::now());
        self.apply(changes);
    }

    /// A popup opened: no tooltip stays.
    pub fn clear(&self) {
        let changes = self.inner.borrow_mut().tips.clear(Instant::now());
        self.apply(changes);
    }

    /// The control whose tooltip is on show or waiting.
    pub fn watching(&self) -> Option<Source> {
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
                Change::Show { anchor, tip } | Change::Update { anchor, tip } => {
                    self.show(anchor, &tip);
                }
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
            self.host.say(
                LogLevel::Warn,
                &format!(
                    "{}: the tooltip timer could not be armed: {error}",
                    self.owner
                ),
            );
        }
    }

    /// Shows `tip` hanging from `anchor`: opens the card, or moves the one that is up and says the new words.
    fn show(&self, anchor: AnchorRect, tip: &Tip) {
        let mut state = self.inner.borrow_mut();
        let Some(place) = state.place.clone() else {
            return;
        };
        let above = tip.above;
        let placement: Placement = Rc::new(move |output, size| hang(output, anchor, size, above));
        let this = self.clone();
        state.card.show(
            &place.handle,
            place.output_rect(),
            tip.bubble(),
            false,
            placement,
            Some(Rc::new(move |size| this.measured(size))),
        );
    }

    fn hide(&self) {
        let generation = self.inner.borrow_mut().card.fade();
        let this = self.clone();
        let _ = self.host.after(
            u32::try_from(FADE_OUT.as_millis()).unwrap_or(u32::MAX),
            move |_| this.close(generation),
        );
    }

    fn close(&self, generation: u64) {
        let mut state = self.inner.borrow_mut();
        let Some(place) = state.place.clone() else {
            return;
        };
        state.card.close(&place.handle, generation);
    }

    /// The bubble measured itself: the card becomes that size and goes where the bubble hangs.
    fn measured(&self, size: (f32, f32)) {
        let mut state = self.inner.borrow_mut();
        let Some(place) = state.place.clone() else {
            return;
        };
        state.card.adopt(&place.handle, place.output_rect(), size);
    }
}
