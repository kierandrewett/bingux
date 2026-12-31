//! The tooltip card: the bubble of `TooltipBubble.qml` shown as a free card that takes no pointer.
//!
//! A surface is not tall enough for a bubble to live in its buffer (the bar is 32 px tall) and a panel's edge would cut it, so a
//! bubble is a card of its own on the overlay band, as tight to the bubble as the bubble's own measure says. [`TooltipCard`] is that
//! card and nothing more: it opens at a place the caller works out, follows the bubble's size once the tree has laid it out, lets
//! the bubble fade out and takes the card away. When a tooltip is due, and where it hangs, is the caller's: the bars and panels
//! of `shell/panes` and the dock each follow their own QML, and [`HoverTip`] is the one-button-at-a-time driver of a toolbar or a
//! search card.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use bingux_ui::desktop::{
    AnchorRect, TooltipDetail, desktop_scope, flat_desktop_scope, tooltip_bubble,
};
use bingux_ui::embed::Appearance;
use bingux_ui::embed::view::WritableUtils;
use bingux_ui::embed::view::*;
use bingux_ui::style::{Desk, DeskMotion};

use crate::content::{Content, Cursor, Damage, Frame, Input};
use crate::embed::EmbedContent;
use crate::look::Caps;
use crate::place::Rect;
use crate::shell::{Handle, PopupId, PopupSpec, Waker};

/// How long the pointer rests before a tooltip shows when none is warm (`Theme.tooltipDelay`).
pub const DELAY: Duration = Duration::from_millis(Desk::TOOLTIP_DELAY_MS);

/// How long after a tooltip hides the next one shows at once (`Theme.tooltipCooldown`).
pub const COOLDOWN: Duration = Duration::from_millis(Desk::TOOLTIP_COOLDOWN_MS);

/// How long the bubble takes to fade out before its card is taken away (`Theme.tooltipMotion`).
pub const FADE_OUT: Duration = Duration::from_millis(DeskMotion::Tooltip.ms());

/// What the card is before the bubble has said how big it is.
pub const FIRST_SIZE: (f32, f32) = (320.0, 96.0);

/// What a bubble says: its line, the hint under it, the rows of detail and the width it may take.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Bubble {
    pub text: String,
    pub supporting: String,
    pub details: Vec<TooltipDetail>,
    /// The widest the bubble gets, when it is not the usual 320 px.
    pub max_width: Option<f32>,
}

impl Bubble {
    /// A bubble that says `text`.
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            ..Self::default()
        }
    }
}

/// What the bubble's tree draws: what it says, whether it is up or fading out, and whether the surface draws the flat palette.
#[derive(Clone, Debug, Default, PartialEq)]
struct View {
    bubble: Bubble,
    shown: bool,
    flat: bool,
}

/// Where a card's top left goes in global logical pixels, given the output's rectangle and the bubble's size.
pub type Placement = Rc<dyn Fn(Rect, (f32, f32)) -> (f64, f64)>;

/// Told how big a bubble turned out.
type SizeHook = Rc<dyn Fn((f32, f32))>;

/// A content that reports how big its bubble turned out each time it paints.
struct Measured {
    inner: EmbedContent,
    measured: Rc<Cell<(f32, f32)>>,
    reported: (f32, f32),
    on_size: Option<SizeHook>,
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
            if let Some(on_size) = &self.on_size {
                on_size(measured);
            }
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

/// The bubble's own root: the bubble in a desktop scope, reporting the size its tree turned out.
fn bubble_content(
    view: State<View>,
    measured: Rc<Cell<(f32, f32)>>,
    first: (f32, f32),
) -> EmbedContent {
    EmbedContent::new(
        move || {
            let view = view.read().clone();
            let measured = Rc::clone(&measured);
            let bubble = tooltip_bubble(view.bubble.text)
                .supporting(view.bubble.supporting)
                .details(view.bubble.details)
                .shown(view.shown);
            let bubble = match view.bubble.max_width {
                Some(width) => bubble.max_width_px(width),
                None => bubble,
            };
            let tree = rect()
                .on_sized(move |event: Event<SizedEventData>| {
                    measured.set((event.area.width(), event.area.height()));
                })
                .child(bubble);
            if view.flat {
                flat_desktop_scope(tree).into_element()
            } else {
                desktop_scope(tree).into_element()
            }
        },
        first,
        1.0,
        Appearance::default(),
    )
}

/// One tooltip's card: open or not, how big its bubble measured, and where it hangs.
pub struct TooltipCard {
    /// The card's node name.
    name: &'static str,
    /// What the card is before the bubble has said how big it is.
    first: (f32, f32),
    /// What the bubble's tree reads; made when the card first opens, so that a card that never opens needs no Freya runtime.
    view: Option<State<View>>,
    card: Option<PopupId>,
    placement: Option<Placement>,
    /// The bubble's size as it last measured itself, and the cell its tree writes each time it lays out.
    size: (f32, f32),
    measured: Rc<Cell<(f32, f32)>>,
    /// Counts shows and fades, so a card that came back is not closed by the fade of the one before.
    generation: u64,
}

impl TooltipCard {
    /// A card named `name` whose first size, before its bubble has measured itself, is `first`.
    pub fn new(name: &'static str, first: (f32, f32)) -> Self {
        Self {
            name,
            first,
            view: None,
            card: None,
            placement: None,
            size: (0.0, 0.0),
            measured: Rc::new(Cell::new((0.0, 0.0))),
            generation: 0,
        }
    }

    /// Whether the card is on the screen (its bubble may be fading out).
    pub fn is_open(&self) -> bool {
        self.card.is_some()
    }

    /// Whether the card is open and its bubble has not yet said how big it is.
    pub fn measuring(&self) -> bool {
        self.card.is_some() && self.size.0 <= 0.0
    }

    /// The size the card has now: the bubble's measure, or the first size until there is one.
    fn size_now(&self) -> (f32, f32) {
        if self.size.0 > 0.0 {
            self.size
        } else {
            self.first
        }
    }

    /// Shows `bubble` at `placement`: opens the card, or says the new words and moves the one that is up, and cancels the close of
    /// a bubble that was fading. `on_size` hears each size the bubble measures, once the card is open.
    pub fn show(
        &mut self,
        handle: &Handle,
        output: Rect,
        bubble: Bubble,
        flat: bool,
        placement: Placement,
        on_size: Option<SizeHook>,
    ) {
        let mut view = *self
            .view
            .get_or_insert_with(|| State::create_global(View::default()));
        view.set(View {
            bubble,
            shown: true,
            flat,
        });
        self.generation += 1;
        self.placement = Some(placement);
        if self.card.is_some() {
            self.reposition(handle, output);
            return;
        }
        let size = self.size_now();
        let at = self.at(output, size);
        let rect = Rect::new(at.0, at.1, f64::from(size.0), f64::from(size.1));
        let content = Measured {
            inner: bubble_content(view, Rc::clone(&self.measured), self.first),
            measured: Rc::clone(&self.measured),
            reported: (0.0, 0.0),
            on_size,
        };
        self.card = Some(handle.open_popup(PopupSpec::overlay(self.name, rect), Box::new(content)));
    }

    /// Says where the bubble hangs from now on: the next reposition goes there.
    pub fn set_placement(&mut self, placement: Placement) {
        self.placement = Some(placement);
    }

    /// Says the card's flat palette changed.
    pub fn set_flat(&mut self, flat: bool) {
        self.edit(|view| {
            let changed = view.flat != flat;
            view.flat = flat;
            changed
        });
    }

    /// Edits the view the bubble's tree reads, if there is one, and writes it back when `edit` says it changed.
    fn edit(&mut self, edit: impl FnOnce(&mut View) -> bool) {
        let Some(mut state) = self.view else {
            return;
        };
        let mut view = state.peek().clone();
        if edit(&mut view) {
            state.set(view);
        }
    }

    /// The bubble fades out. The card goes when [`close`](Self::close) is called with the generation this returns, unless another
    /// bubble was shown first.
    pub fn fade(&mut self) -> u64 {
        self.edit(|view| {
            view.shown = false;
            true
        });
        self.generation += 1;
        self.generation
    }

    /// Takes the card away if no bubble was shown or faded since `generation`.
    pub fn close(&mut self, handle: &Handle, generation: u64) {
        if self.generation == generation {
            self.close_now(handle);
        }
    }

    /// Takes the card away at once, with its bubble.
    pub fn close_now(&mut self, handle: &Handle) {
        self.generation += 1;
        if let Some(card) = self.card.take() {
            handle.close_popup(card);
        }
    }

    /// Forgets the bubble's measure, so that the next card opens at its first size: a driver whose bubbles say different words each
    /// time wants the measure of the words, not of the bubble before.
    pub fn forget_size(&mut self) {
        self.size = (0.0, 0.0);
        self.measured.set((0.0, 0.0));
    }

    /// The bubble measured itself: the card becomes that size and goes where the bubble hangs.
    pub fn adopt(&mut self, handle: &Handle, output: Rect, size: (f32, f32)) {
        self.size = size;
        self.reposition(handle, output);
    }

    /// Follows the bubble's own measure, for a caller that is turned on its own clock and does not hear when the bubble
    /// measured itself.
    pub fn follow(&mut self, handle: &Handle, output: Rect) {
        let measured = self.measured.get();
        if self.card.is_some() && measured.0 > 0.0 && measured != self.size {
            self.adopt(handle, output, measured);
        }
    }

    /// Moves and resizes the open card to where the bubble hangs, in the output as it is now.
    pub fn reposition(&self, handle: &Handle, output: Rect) {
        let Some(card) = self.card else {
            return;
        };
        let size = self.size_now();
        let at = self.at(output, size);
        handle.resize_popup(card, (f64::from(size.0), f64::from(size.1)));
        handle.set_popup_number(card, "x", at.0);
        handle.set_popup_number(card, "y", at.1);
    }

    fn at(&self, output: Rect, size: (f32, f32)) -> (f64, f64) {
        self.placement
            .as_ref()
            .map_or((output.x, output.y), |place| place(output, size))
    }
}

/// Where a bubble that hangs from `anchor`, in the output's own pixels, goes: under it (`BarTooltip.qml`), or over it when `above`.
pub fn hang(output: Rect, anchor: AnchorRect, bubble: (f32, f32), above: bool) -> (f64, f64) {
    let surface = (output.width as f32, output.height as f32);
    let (x, y) = if above {
        anchor.tooltip_position_above(bubble, surface)
    } else {
        anchor.tooltip_position(bubble, surface)
    };
    (output.x + f64::from(x), output.y + f64::from(y))
}

/// The tooltip of a toolbar or a card that shows one button's bubble at a time, turned on the owner's own clock: the pointer rests on
/// a button for [`DELAY`], the bubble fades in, and it fades out
/// over [`FADE_OUT`] once the pointer leaves. A second button while a bubble is up takes its place at once, as the QML shows a
/// tooltip without its delay while another is warm.
pub struct HoverTip {
    card: TooltipCard,
    /// The button's box in the output's own pixels and what the bubble says, while the pointer rests on it.
    anchor: Option<AnchorRect>,
    text: String,
    due: Option<Instant>,
    /// When the fade-out ends and the card goes, once the pointer has left.
    leaving: Option<Instant>,
}

impl HoverTip {
    /// A driver for a card named `name`.
    pub fn new(name: &'static str) -> Self {
        Self {
            card: TooltipCard::new(name, FIRST_SIZE),
            anchor: None,
            text: String::new(),
            due: None,
            leaving: None,
        }
    }

    /// The pointer arrived at a button (`Some`: its box and what the bubble says) or left it (`None`).
    pub fn hovered(&mut self, hover: Option<(AnchorRect, String)>, now: Instant) {
        match hover {
            Some((anchor, text)) => {
                let changed = self.text != text;
                self.anchor = Some(anchor);
                self.text = text;
                if self.card.is_open() {
                    if changed {
                        // Another button while a bubble is up: that bubble goes and the next one comes at once.
                        self.card.fade();
                        self.leaving = Some(now);
                        self.due = Some(now);
                    } else {
                        // The same button again: the bubble that was fading is up again.
                        self.leaving = None;
                        self.revive();
                    }
                } else if self.due.is_none() {
                    self.due = Some(now + DELAY);
                }
            }
            None => {
                self.anchor = None;
                self.due = None;
                if self.card.is_open() {
                    self.card.fade();
                    self.leaving.get_or_insert(now + FADE_OUT);
                }
            }
        }
    }

    /// Puts the bubble that was fading back up, without moving the card.
    fn revive(&mut self) {
        self.card.edit(|view| {
            view.shown = true;
            true
        });
    }

    /// Whether a bubble is up or about to be.
    pub fn busy(&self) -> bool {
        self.due.is_some() || self.card.is_open()
    }

    /// When the tip next needs a turn.
    pub fn next_due(&self) -> Option<Instant> {
        let measuring = self
            .card
            .measuring()
            .then(|| Instant::now() + Duration::from_millis(16));
        [self.due, self.leaving, measuring]
            .into_iter()
            .flatten()
            .min()
    }

    /// Drops the bubble at once (the card closed, or a menu opened).
    pub fn clear(&mut self, handle: &Handle) {
        self.anchor = None;
        self.due = None;
        self.leaving = None;
        self.close(handle);
    }

    /// Takes the card away with its measure.
    fn close(&mut self, handle: &Handle) {
        self.card.close_now(handle);
        self.card.forget_size();
    }

    /// Opens the card when the delay is over, follows the bubble's measure, and closes it once it has faded out.
    ///
    /// `output` is the output's rectangle in global logical pixels, which the anchor is in the pixels of; `place` says where a bubble
    /// of a size hangs from the anchor on it. Without an output the bubble goes.
    pub fn pump(
        &mut self,
        now: Instant,
        handle: &Handle,
        output: Option<Rect>,
        flat: bool,
        place: impl Fn(Rect, AnchorRect, (f32, f32)) -> (f64, f64) + Clone + 'static,
    ) {
        let Some(output) = output else {
            self.clear(handle);
            return;
        };
        if let Some(anchor) = self.anchor
            && !self.card.is_open()
            && self.due.is_some_and(|due| now >= due)
        {
            self.due = None;
            let place = place.clone();
            self.card.show(
                handle,
                output,
                Bubble::new(self.text.clone()),
                flat,
                Rc::new(move |output, size| place(output, anchor, size)),
                None,
            );
        }
        if self.card.is_open() {
            if self.leaving.is_some_and(|end| now >= end) {
                self.leaving = None;
                self.close(handle);
            } else {
                self.card.set_flat(flat);
                if let Some(anchor) = self.anchor {
                    self.card
                        .set_placement(Rc::new(move |output, size| place(output, anchor, size)));
                }
                self.card.follow(handle, output);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn button() -> AnchorRect {
        AnchorRect {
            x: 1000.0,
            y: 998.0,
            width: 36.0,
            height: 36.0,
        }
    }

    #[test]
    fn a_bubble_hangs_under_its_control_and_over_it_when_asked() {
        let output = Rect::new(0.0, 0.0, 1920.0, 1080.0);
        let bell = AnchorRect {
            x: 1872.0,
            y: 0.0,
            width: 48.0,
            height: 32.0,
        };
        assert_eq!(
            hang(output, bell, (220.0, 62.0), false),
            (1692.0, 40.0),
            "8 px under the control, kept 8 px inside the right edge"
        );
        assert_eq!(
            hang(output, button(), (120.0, 36.0), true),
            (1018.0 - 60.0, 998.0 - 3.0 - 36.0),
            "centred over the control, 3 px clear of it"
        );
        let high = AnchorRect {
            y: 10.0,
            ..button()
        };
        assert_eq!(
            hang(output, high, (120.0, 36.0), true).1,
            10.0 + 36.0 + 3.0,
            "with no room over it, the bubble goes under it"
        );
    }

    #[test]
    fn a_bubble_hangs_from_an_output_that_does_not_start_at_the_origin() {
        let second = Rect::new(1920.0, 0.0, 1280.0, 720.0);
        let search = AnchorRect {
            x: 0.0,
            y: 0.0,
            width: 48.0,
            height: 32.0,
        };
        assert_eq!(hang(second, search, (100.0, 40.0), false), (1928.0, 40.0));
    }

    #[test]
    fn the_bubble_waits_half_a_second_and_goes_when_the_pointer_leaves() {
        let mut tip = HoverTip::new("test-tip");
        let now = Instant::now();
        tip.hovered(Some((button(), "Settings".to_owned())), now);
        assert_eq!(tip.next_due(), Some(now + DELAY));
        tip.hovered(None, now + Duration::from_millis(100));
        assert!(!tip.busy(), "the pointer left before the delay was over");
    }

    #[test]
    fn the_fade_is_the_tooltip_motion() {
        assert_eq!(FADE_OUT, Duration::from_millis(160));
        assert_eq!(DELAY, Duration::from_millis(500));
        assert_eq!(COOLDOWN, Duration::from_millis(1000));
    }
}
