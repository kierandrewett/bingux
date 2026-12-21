//! Pages that slide: when the shown page changes, the old one leaves sideways and the new one arrives from the same side
//! (`CalendarPopup.qml`'s month pages).
//!
//! [`slide_pages`] holds a page, named by a key. Give it a page with another key and the old one slides out one page-width while it dims a little, as the new
//! one slides in from the opposite side and brightens, over 240 ms along an out cubic. The box keeps the page's size, clips what
//! slides outside it, and reduced motion changes the page at once. Which side the new page comes from is the caller's
//! [`SlidePages::direction`]: `1` brings it from the end (the next month), `-1` from the start.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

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

impl Component for SlidePages {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let motion = tokens.motion(SLIDE_MS);
        let last = use_hook(|| Rc::new(RefCell::new((self.key, self.page.clone()))));
        // What the previous render drew, taken before this one's replaces it.
        let previous = last.replace((self.key, self.page.clone()));
        let outgoing = use_state(|| None::<Element>);
        let direction = use_state(|| self.direction);
        let mut size = use_state(|| (0.0_f32, 0.0_f32));
        let swap = use_state(|| 0_u64);
        let mut slide = use_animation(move |conf| {
            conf.on_creation(OnCreation::Finish);
            AnimNum::new(0.0, 1.0)
                .time(motion)
                .function(Curve::OutCubic.function())
                .ease(Ease::Out)
        });
        let (side, key) = (self.direction, self.key);
        use_side_effect_with_deps(&self.key, move |_: &u64| {
            let mut outgoing = outgoing;
            let mut direction = direction;
            let mut swap = swap;
            let (before, page) = previous.clone();
            if before == key {
                return;
            }
            outgoing.set(Some(page));
            direction.set(side);
            let current = swap.peek().wrapping_add(1);
            swap.set(current);
            slide.reset();
            slide.start();
            spawn(async move {
                timer(Duration::from_millis(motion)).await;
                if *swap.peek() == current {
                    outgoing.set(None);
                }
            });
        });
        let progress = slide.get().value();
        let (width, height) = *size.read();
        let ((out_x, out_opacity), (in_x, in_opacity)) = slide_layers(
            *direction.read(),
            width,
            if outgoing.read().is_some() {
                progress
            } else {
                1.0
            },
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
        if let Some(previous) = outgoing.read().clone() {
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
