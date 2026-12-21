//! Pages that slide: when the shown page changes, the old one leaves sideways and the new one arrives from the same side
//! (`CalendarPopup.qml`'s month pages).
//!
//! [`slide_pages`] holds a page, named by a key. Give it a page with another key and the old one slides out one page-width while it dims a little, as the new
//! one slides in from the opposite side and brightens, over 240 ms along an out cubic. The box keeps the page's size, clips what
//! slides outside it, and reduced motion changes the page at once. Which side the new page comes from is the caller's
//! [`SlidePages::direction`]: `1` brings it from the end (the next month), `-1` from the start.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use freya::animation::*;
use freya::prelude::*;

use crate::style::{Curve, Tw, clip};
use crate::surface::use_tokens;

/// How long a page takes to slide, before reduced motion (`Theme.calendarPageMotion`).
pub const SLIDE_MS: u64 = 240;

/// How much the pages dim while they move: the outgoing page ends this much dimmer and the incoming one starts this much
/// dimmer.
pub const SLIDE_DIM: f32 = 0.25;

/// Where a page is `progress` (0 to 1) through a slide of `width` px, and how opaque: `(x, opacity)` of the outgoing page and
/// of the incoming one.
pub fn slide_layers(direction: i32, width: f32, progress: f32) -> ((f32, f32), (f32, f32)) {
    let side = direction.signum() as f32;
    (
        (-side * width * progress, 1.0 - progress * SLIDE_DIM),
        (
            side * width * (1.0 - progress),
            1.0 - SLIDE_DIM + progress * SLIDE_DIM,
        ),
    )
}

/// The page that is shown. See the [module](self).
#[derive(Clone, PartialEq)]
pub struct SlidePages {
    key: u64,
    page: Element,
    direction: i32,
}

/// A box that shows `page`, which `key` names (the month it draws), and slides to the next page when `key` changes. A page
/// with the same key replaces the one on show in place, as a selection changing inside one month does.
pub fn slide_pages(key: u64, page: impl Into<Element>) -> SlidePages {
    SlidePages {
        key,
        page: page.into(),
        direction: 1,
    }
}

impl SlidePages {
    /// The side the next page comes from: `1` the end, `-1` the start.
    pub fn direction(mut self, direction: i32) -> Self {
        self.direction = direction;
        self
    }
}

/// A page on its way out: what was shown before the key changed, and the side the new page comes from.
type Departure = (Element, i32);

impl Component for SlidePages {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let motion = tokens.motion(SLIDE_MS);
        // What the last render drew, and the page a change of key sends away. An animation is made once and keeps the closure of
        // the first render, so what changes from render to render reaches it through this cell.
        let last = use_hook(|| Rc::new(RefCell::new((self.key, self.page.clone()))));
        let departing = use_hook(|| Rc::new(RefCell::new(None::<Departure>)));
        let length = use_hook(|| Rc::new(Cell::new(motion)));
        length.set(motion);
        {
            let mut drawn = last.borrow_mut();
            if drawn.0 != self.key {
                *departing.borrow_mut() = Some((drawn.1.clone(), self.direction));
            }
            *drawn = (self.key, self.page.clone());
        }
        let mut size = use_state(|| (0.0_f32, 0.0_f32));
        // A change of key restarts the slide in this very render, so the frame that shows the new page already has the old one at
        // the start of its way out.
        let duration = Rc::clone(&length);
        let slide = use_animation_with_dependencies(&self.key, move |conf, _: &u64| {
            conf.on_creation(OnCreation::Finish);
            if duration.get() == 0 {
                conf.on_change(OnChange::Finish);
            } else {
                conf.on_change(OnChange::Rerun);
            }
            AnimNum::new(0.0, 1.0)
                .time(duration.get())
                .function(Curve::OutCubic.function())
                .ease(Ease::Out)
        });
        let progress = slide.get().value();
        let leaving = if progress < 1.0 {
            departing.borrow().clone()
        } else {
            departing.borrow_mut().take();
            None
        };
        let (width, height) = *size.read();
        let ((out_x, out_opacity), (in_x, in_opacity)) = slide_layers(
            leaving.as_ref().map_or(self.direction, |(_, side)| *side),
            width,
            if leaving.is_some() { progress } else { 1.0 },
        );
        let incoming = rect()
            .offset_x(in_x)
            .opacity(in_opacity)
            .on_sized(move |event: Event<SizedEventData>| {
                let next = (event.area.width(), event.area.height());
                if *size.peek() != next {
                    size.set(next);
                }
            })
            .child(self.page.clone());
        let mut container = rect()
            .tw(&tokens, &[clip()])
            .min_height(Size::px(height))
            .child(incoming);
        if let Some((previous, _)) = leaving {
            container = container.child(
                rect()
                    .position(Position::new_absolute().top(0.0).left(0.0))
                    .width(Size::px(width))
                    .offset_x(out_x)
                    .opacity(out_opacity)
                    .child(previous),
            );
        }
        container
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn at_the_start_the_old_page_is_in_place_and_the_new_one_is_a_page_away_and_dim() {
        let ((out_x, out_opacity), (in_x, in_opacity)) = slide_layers(1, 336.0, 0.0);
        assert_eq!((out_x, out_opacity), (0.0, 1.0));
        assert_eq!((in_x, in_opacity), (336.0, 0.75));
    }

    #[test]
    fn at_the_end_the_old_page_is_a_page_away_and_dim_and_the_new_one_is_in_place() {
        let ((out_x, out_opacity), (in_x, in_opacity)) = slide_layers(1, 336.0, 1.0);
        assert_eq!((out_x, out_opacity), (-336.0, 0.75));
        assert_eq!((in_x, in_opacity), (0.0, 1.0));
    }

    #[test]
    fn the_other_direction_mirrors_it() {
        let ((out_x, _), (in_x, _)) = slide_layers(-1, 100.0, 0.5);
        assert_eq!((out_x, in_x), (50.0, -50.0));
    }
}
