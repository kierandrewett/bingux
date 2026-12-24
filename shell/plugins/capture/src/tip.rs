//! The toolbar's tooltips (`ShellTooltip` on the mode buttons, the shutter, the cursor and settings toggles and the close button): a
//! bubble in a free card over the toolbar.
//!
//! The card is a tight buffer, so a bubble that hangs under the button, past the card's edge, cannot live in it. It is a card of
//! its own that takes no pointer, as tight to the bubble as the bubble's own measure says. It goes over the button, or under it when
//! there is no room (`tooltip_position_above`). It appears after 500 ms of rest on the button, fades in, and fades out over 160 ms when the pointer leaves (`Theme.tooltipDelay`, `Theme.tooltipMotion`).

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use bingux_shell_host::embed::EmbedContent;
use bingux_shell_host::{
    Caps, Content, Cursor, Damage, Frame, Handle, Input, Look, PopupId, PopupSpec, Rect, Waker,
};
use bingux_ui::desktop::{AnchorRect, desktop_scope, flat_desktop_scope, tooltip_bubble};
use bingux_ui::embed::view::*;
use bingux_ui::embed::{Appearance, Shared};

/// How long the pointer rests on the button before the bubble shows.
pub const DELAY: Duration = Duration::from_millis(500);
/// How long the bubble takes to fade out before its card is taken away.
pub const FADE_OUT: Duration = Duration::from_millis(160);
/// What the card is before the bubble has said how big it is.
const FIRST_SIZE: (f32, f32) = (320.0, 96.0);

/// The bubble's tree, reporting the size it turned out.
fn bubble_root(
    text: String,
    shown: Shared<bool>,
    flat: Shared<bool>,
    measured: Rc<Cell<(f32, f32)>>,
) -> impl IntoElement {
    let up = shown.use_value();
    let tree = rect()
        .on_sized(move |event: Event<SizedEventData>| {
            measured.set((event.area.width(), event.area.height()));
        })
        .child(tooltip_bubble(text).shown(up));
    if flat.use_value() {
        flat_desktop_scope(tree).into_element()
    } else {
        desktop_scope(tree).into_element()
    }
}

/// A content that records how big its bubble turned out each time it paints.
struct Measured {
    inner: EmbedContent,
}

impl Content for Measured {
    fn resize(&mut self, width: f64, height: f64, scale: f64, caps: &Caps) {
        self.inner.resize(width, height, scale, caps);
    }

    fn input(&mut self, _input: &Input) {}

    fn tick(&mut self, now: Instant) {
        self.inner.tick(now);
    }

    fn next_frame_due(&self) -> Option<Instant> {
        self.inner.next_frame_due()
    }

    fn render(&mut self, frame: &mut Frame) -> Damage {
        self.inner.render(frame)
    }

    fn cursor(&self) -> Cursor {
        Cursor::Default
    }

    fn motion_ended(&mut self, property: &str, completed: bool) {
        self.inner.motion_ended(property, completed);
    }

    fn set_waker(&mut self, waker: Waker) {
        self.inner.set_waker(waker);
    }
}

/// The card of a bubble that is up.
struct Up {
    id: PopupId,
    shown: Shared<bool>,
    measured: Rc<Cell<(f32, f32)>>,
    /// The size the card was last given.
    size: (f32, f32),
    /// When the fade-out ends and the card goes, once the pointer has left.
    leaving: Option<Instant>,
}

/// The tooltip of a button: when it is due, whether it is up, and where.
#[derive(Default)]
pub struct Tip {
    /// The button's box in the output's own pixels, and what the bubble says, while the pointer rests on it.
    anchor: Option<AnchorRect>,
    text: String,
    due: Option<Instant>,
    up: Option<Up>,
}

impl Tip {
    /// The pointer arrived at the button (`Some`) or left it (`None`).
    pub fn hovered(&mut self, hover: Option<(AnchorRect, String)>, now: Instant) {
        match hover {
            Some((anchor, text)) => {
                let changed = self.text != text;
                self.anchor = Some(anchor);
                self.text = text;
                match &mut self.up {
                    // Another button while a bubble is up: that bubble goes and the next one comes at once (the QML shows a
                    // tooltip without its delay while another is warm).
                    Some(up) if changed => {
                        up.shown.set(false);
                        up.leaving = Some(now);
                        self.due = Some(now);
                    }
                    Some(up) => {
                        up.shown.set(true);
                        up.leaving = None;
                    }
                    None if self.due.is_none() => self.due = Some(now + DELAY),
                    None => {}
                }
            }
            None => {
                self.anchor = None;
                self.due = None;
                if let Some(up) = &mut self.up {
                    up.shown.set(false);
                    up.leaving.get_or_insert(now + FADE_OUT);
                }
            }
        }
    }

    /// Whether a bubble is up or about to be.
    pub fn busy(&self) -> bool {
        self.due.is_some() || self.up.is_some()
    }

    /// When the tip next needs a turn.
    pub fn next_due(&self) -> Option<Instant> {
        let leaving = self.up.as_ref().and_then(|up| up.leaving);
        let measuring = self
            .up
            .as_ref()
            .filter(|up| up.size == FIRST_SIZE)
            .map(|_| Instant::now() + Duration::from_millis(16));
        [self.due, leaving, measuring].into_iter().flatten().min()
    }

    /// Drops the bubble at once (the card closed, or a menu opened).
    pub fn clear(&mut self, handle: &Handle) {
        self.anchor = None;
        self.due = None;
        if let Some(up) = self.up.take() {
            handle.close_popup(up.id);
        }
    }

    /// Opens the card when the delay is over, follows the bubble's measure, and closes it once it has faded out.
    ///
    /// `output` is the output's rectangle in global logical pixels; the anchor is in the output's own pixels.
    pub fn pump(
        &mut self,
        now: Instant,
        handle: &Handle,
        output: Option<Rect>,
        flat: &Shared<bool>,
    ) {
        let Some(output) = output else {
            self.clear(handle);
            return;
        };
        let text = self.text.clone();
        let card = output;
        if let Some(anchor) = self.anchor
            && self.up.is_none()
            && self.due.is_some_and(|due| now >= due)
        {
            self.due = None;
            let measured = Rc::new(Cell::new((0.0f32, 0.0f32)));
            let shown = Shared::new(true);
            let (tree_text, tree_shown, tree_flat, tree_measured) = (
                text.clone(),
                shown.clone(),
                flat.clone(),
                Rc::clone(&measured),
            );
            let inner = EmbedContent::new(
                move || {
                    bubble_root(
                        tree_text.clone(),
                        tree_shown.clone(),
                        tree_flat.clone(),
                        Rc::clone(&tree_measured),
                    )
                },
                FIRST_SIZE,
                1.0,
                Appearance::default(),
            );
            let at = place(card, output, anchor, FIRST_SIZE);
            let mut spec = PopupSpec::new(
                "bingux-capture-tip",
                Rect::new(at.0, at.1, 0.0, 0.0),
                (f64::from(FIRST_SIZE.0), f64::from(FIRST_SIZE.1)),
            );
            spec.rect = Some(Rect::new(
                at.0,
                at.1,
                f64::from(FIRST_SIZE.0),
                f64::from(FIRST_SIZE.1),
            ));
            spec.free = true;
            spec.input = false;
            spec.keyboard = false;
            spec.close_on_escape = false;
            spec.look = Look::default();
            let id = handle.open_popup(spec, Box::new(Measured { inner }));
            self.up = Some(Up {
                id,
                shown,
                measured,
                size: FIRST_SIZE,
                leaving: None,
            });
        }
        let mut gone = false;
        if let Some(up) = &mut self.up {
            if up.leaving.is_some_and(|end| now >= end) {
                gone = true;
            } else if let Some(anchor) = self.anchor {
                let measured = up.measured.get();
                if measured.0 > 0.0 && (measured != up.size) {
                    up.size = measured;
                    let at = place(card, output, anchor, measured);
                    handle.resize_popup(up.id, (f64::from(measured.0), f64::from(measured.1)));
                    handle.set_popup_number(up.id, "x", at.0);
                    handle.set_popup_number(up.id, "y", at.1);
                }
            }
        }
        if gone && let Some(up) = self.up.take() {
            handle.close_popup(up.id);
        }
    }
}

/// Where the bubble's top left goes in global logical pixels: centred over the button, 3 px clear of it, or under it when there is no
/// room, kept 8 px inside the output. `anchor` is in the output's own pixels.
pub fn place(_card: Rect, output: Rect, anchor: AnchorRect, bubble: (f32, f32)) -> (f64, f64) {
    let (x, y) = anchor.tooltip_position_above(bubble, (output.width as f32, output.height as f32));
    (output.x + f64::from(x), output.y + f64::from(y))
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
    fn the_bubble_hangs_over_the_button_and_goes_under_it_when_there_is_no_room() {
        let output = Rect::new(0.0, 0.0, 1920.0, 1080.0);
        let at = place(output, output, button(), (120.0, 36.0));
        assert_eq!(at, (1018.0 - 60.0, 998.0 - 3.0 - 36.0));
        let high = AnchorRect {
            y: 10.0,
            ..button()
        };
        assert_eq!(
            place(output, output, high, (120.0, 36.0)).1,
            10.0 + 36.0 + 3.0
        );
    }

    #[test]
    fn the_bubble_waits_half_a_second_and_goes_when_the_pointer_leaves() {
        let mut tip = Tip::default();
        let now = Instant::now();
        tip.hovered(Some((button(), "Settings".to_owned())), now);
        assert_eq!(tip.next_due(), Some(now + DELAY));
        tip.hovered(None, now + Duration::from_millis(100));
        assert!(!tip.busy(), "the pointer left before the delay was over");
    }
}
