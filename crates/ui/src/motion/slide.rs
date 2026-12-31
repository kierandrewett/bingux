//! Pages that slide: when the shown page changes, the old one leaves sideways and the new one arrives from the same side
//! (`CalendarPopup.qml`'s month pages).
//!
//! [`slide_pages`] holds a page, named by a key. Give it a page with another key and the old one slides out one page-width while it
//! dims a little, as the new one slides in from the opposite side and brightens, over 240 ms along an out cubic. The box keeps the
//! page's size, clips what slides outside it, and reduced motion changes the page at once. Which side the new page comes from is the
//! caller's [`SlidePages::direction`]: `1` brings it from the end (the next month), `-1` from the start.
//!
//! A page that comes while others are still moving takes every one of them on from where it is drawn: the page that was arriving
//! turns round and leaves from the place it had reached, the pages already leaving keep their way out, and the slide of the new
//! page starts over. Nothing jumps and nothing waits its turn.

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

/// A page on screen while a slide runs: where it was drawn (`x`, opacity) when the slide began, and where the slide takes it.
#[derive(Clone)]
struct Layer {
    page: Element,
    from: (f32, f32),
    to: (f32, f32),
}

impl Layer {
    /// Where the layer is `progress` of the way.
    fn at(&self, progress: f32) -> (f32, f32) {
        (
            self.from.0 + (self.to.0 - self.from.0) * progress,
            self.from.1 + (self.to.1 - self.from.1) * progress,
        )
    }

    fn is_at_rest(&self) -> bool {
        (self.from.0 - self.to.0).abs() < 0.01 && (self.from.1 - self.to.1).abs() < 0.001
    }
}

/// What the box has drawn: the page it shows now, the pages still leaving, and where each was drawn last (so a new page that
/// comes while they move takes each from where it is).
struct Stage {
    key: u64,
    page: Element,
    /// Where the page shown now starts this slide; it ends in place.
    arrives: (f32, f32),
    leaving: Vec<Layer>,
    /// Where the shown page and each leaving page were drawn in the last render.
    drawn_page: (f32, f32),
    drawn_leaving: Vec<(f32, f32)>,
}

const REST: (f32, f32) = (0.0, 1.0);

impl Stage {
    fn new(key: u64, page: Element) -> Self {
        Self {
            key,
            page,
            arrives: REST,
            leaving: Vec::new(),
            drawn_page: REST,
            drawn_leaving: Vec::new(),
        }
    }

    /// A page with another key: the shown page starts to leave from where it was drawn, the pages already leaving go on to where
    /// they were going from where they were drawn, and the new page comes from `side` of the box (`width` px wide).
    fn change(&mut self, key: u64, page: Element, side: f32, width: f32) {
        let mut leaving: Vec<Layer> = self
            .leaving
            .iter()
            .zip(&self.drawn_leaving)
            .map(|(layer, drawn)| Layer {
                page: layer.page.clone(),
                from: *drawn,
                to: layer.to,
            })
            .collect();
        leaving.push(Layer {
            page: std::mem::replace(&mut self.page, page),
            from: self.drawn_page,
            to: (-side * width, 1.0 - SLIDE_DIM),
        });
        leaving.retain(|layer| !layer.is_at_rest());
        self.leaving = leaving;
        self.arrives = (side * width, 1.0 - SLIDE_DIM);
        self.key = key;
    }
}

impl Component for SlidePages {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let motion = tokens.motion(SLIDE_MS);
        // What the last render drew. An animation is made once and keeps the closure of the first render, so what changes from
        // render to render reaches it through these cells.
        let stage = use_hook(|| Rc::new(RefCell::new(Stage::new(self.key, self.page.clone()))));
        let length = use_hook(|| Rc::new(Cell::new(motion)));
        length.set(motion);
        let mut size = use_state(|| (0.0_f32, 0.0_f32));
        let (width, height) = *size.read();
        if stage.borrow().key != self.key {
            let side = self.direction.signum() as f32;
            stage
                .borrow_mut()
                .change(self.key, self.page.clone(), side, width);
        } else {
            stage.borrow_mut().page = self.page.clone();
        }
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
        let mut stage = stage.borrow_mut();
        if progress >= 1.0 {
            stage.leaving.clear();
            stage.arrives = REST;
        }
        let shown = Layer {
            page: stage.page.clone(),
            from: stage.arrives,
            to: REST,
        }
        .at(progress);
        let leaving: Vec<((f32, f32), Element)> = stage
            .leaving
            .iter()
            .map(|layer| (layer.at(progress), layer.page.clone()))
            .collect();
        stage.drawn_page = shown;
        stage.drawn_leaving = leaving.iter().map(|(at, _)| *at).collect();
        drop(stage);
        let incoming = rect()
            .offset_x(shown.0)
            .opacity(shown.1)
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
        for ((x, opacity), page) in leaving {
            container = container.child(
                rect()
                    .position(Position::new_absolute().top(0.0).left(0.0))
                    .width(Size::px(width))
                    .offset_x(x)
                    .opacity(opacity)
                    .child(page),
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

#[cfg(test)]
#[path = "slide_frames.rs"]
mod frames;
