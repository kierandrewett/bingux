//! A column that is as tall as its content up to a limit and scrolls beyond it: the list of a detail page of the control centre
//! (`ControlCentreDetails.qml: deviceList`, whose height is the sections' plus 8 and which gives way to the card's room).

use freya::prelude::*;

use crate::component::ComponentName;
use crate::surface::use_tokens;

/// How far the list's top edge fades once the list has scrolled (`ControlCentreDetails.qml:307-310`, `deviceList.topFade`).
const TOP_FADE: f32 = 16.0;
/// How far its bottom edge fades while more of the list is below (`ControlCentreDetails.qml:313-316`, `bottomFade`).
const BOTTOM_FADE: f32 = 20.0;

/// `content` in a scroll view that is as tall as it, to at most `max` px.
pub fn capped_scroll(content: impl Into<Element>, max: f32) -> CappedScroll {
    CappedScroll {
        content: content.into(),
        max,
        tail: 0.0,
    }
}

/// See [`capped_scroll`].
pub struct CappedScroll {
    content: Element,
    max: f32,
    tail: f32,
}

impl CappedScroll {
    /// Room below the content, inside the scrolled area (`contentHeight: sections.implicitHeight + 8`).
    pub fn tail(mut self, px: f32) -> Self {
        self.tail = px;
        self
    }
}

/// The content is an element, which cannot be compared: the view draws again whenever its owner does.
impl PartialEq for CappedScroll {
    fn eq(&self, _: &Self) -> bool {
        false
    }
}

impl Component for CappedScroll {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let mut measured = use_state(|| 0.0_f32);
        let controller = use_hook(|| ScrollController::new(0, 0));
        let inner = rect()
            .width(Size::fill())
            .on_sized(move |event: Event<SizedEventData>| {
                measured.set_if_modified(event.area.height())
            })
            .child(self.content.clone())
            .child(rect().width(Size::fill()).height(Size::px(self.tail)));
        let height = if measured() > 0.0 {
            measured().min(self.max)
        } else {
            self.max
        };
        // The list's top and bottom edges fade where more of it is beyond them, on the glass look only: the flat look has no
        // layers to mask (`layer.enabled: scrollable && (topFade > 0 || bottomFade > 0) && !Theme.softwareRendering`). The bottom
        // edge counts from the last row, not from the room under it (`contentHeight - 8`).
        let (_, offset): (i32, i32) = controller.into();
        let scrolled = (-offset).max(0) as f32;
        let scrollable = measured() > height + 1.0;
        let top = (scrolled / TOP_FADE).clamp(0.0, 1.0);
        let bottom = ((measured() - self.tail - height - scrolled).max(0.0) / BOTTOM_FADE).min(1.0);
        let fade = (scrollable && !tokens.reduce_transparency && (top > 0.0 || bottom > 0.0))
            .then_some(EdgeFade {
                top: TOP_FADE,
                top_strength: top,
                bottom: BOTTOM_FADE,
                bottom_strength: bottom,
                bottom_shift: 0.0,
            });
        rect()
            .component("CappedScroll")
            .width(Size::fill())
            .edge_fade(fade)
            .child(
                ScrollView::new_controlled(controller)
                    .width(Size::fill())
                    .height(Size::px(height))
                    .child(inner),
            )
    }
}
