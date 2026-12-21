//! A column that is as tall as its content up to a limit and scrolls beyond it: the list of a detail page of the control centre
//! (`ControlCentreDetails.qml: deviceList`, whose height is the sections' plus 8 and which gives way to the card's room).

use freya::prelude::*;

use crate::component::ComponentName;

/// `content` in a scroll view that is as tall as it, to at most `max` px.
pub fn capped_scroll(content: impl Into<Element>, max: f32) -> CappedScroll {
    CappedScroll {
        content: content.into(),
        max,
    }
}

/// See [`capped_scroll`].
pub struct CappedScroll {
    content: Element,
    max: f32,
}

/// The content is an element, which cannot be compared: the view draws again whenever its owner does.
impl PartialEq for CappedScroll {
    fn eq(&self, _: &Self) -> bool {
        false
    }
}

impl Component for CappedScroll {
    fn render(&self) -> impl IntoElement {
        let mut measured = use_state(|| 0.0_f32);
        let inner = rect()
            .width(Size::fill())
            .on_sized(move |event: Event<SizedEventData>| measured.set_if_modified(event.area.height()))
            .child(self.content.clone());
        let height = if measured() > 0.0 {
            measured().min(self.max)
        } else {
            self.max
        };
        rect()
            .component("CappedScroll")
            .width(Size::fill())
            .child(
                ScrollView::new()
                    .width(Size::fill())
                    .height(Size::px(height))
                    .child(inner),
            )
    }
}
