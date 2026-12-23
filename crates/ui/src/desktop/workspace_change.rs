//! The workspace change card: `WorkspaceChangeSurface.qml`.
//!
//! One short card that names the workspace a person has just changed to: "Workspace 2" in the muted small text over the
//! workspace's name in the heading's semibold, both on one line each and cut short with an ellipsis when the card is too
//! narrow. The card is as wide as the host says (`min(Theme.osdWidth, output width - 2 x Theme.osdPadding)`) and as tall as its
//! two lines and the 16 px of padding round them.

use freya::prelude::*;

use super::{ChromeDraw, paint};
use crate::component::ComponentName;
use crate::style::desktop::{DESK_CAPTION, DESK_HEADING, card_frame, space};
use crate::style::*;
use crate::surface::use_tokens;
use crate::typography::TextStyle;

/// The number's line: `Theme.fontSmall` in the muted colour with tabular figures (`WorkspaceChangeSurface.qml:81-92`).
const NUMBER: TextStyle = TextStyle {
    tabular: true,
    ..DESK_CAPTION
};

/// The most the output keeps clear of the card at each side: `Theme.osdPadding` (`WorkspaceChangeSurface.qml:47`).
pub const CHANGE_MARGIN: f32 = 16.0;

/// The card for workspace `number` (counted from 1) called `name`.
pub fn workspace_change_card(number: u32, name: impl Into<String>) -> WorkspaceChangeCard {
    WorkspaceChangeCard {
        number,
        name: name.into(),
        width: None,
        draw: ChromeDraw::Host,
        on_size: None,
    }
}

/// See [`workspace_change_card`].
#[derive(PartialEq)]
pub struct WorkspaceChangeCard {
    number: u32,
    name: String,
    width: Option<f32>,
    draw: ChromeDraw,
    on_size: Option<EventHandler<(f32, f32)>>,
}

impl WorkspaceChangeCard {
    /// The card's width when less than [`Dim::DeskOsd`] is free: at most 360 px, as the OSD card is.
    pub fn width(mut self, width: f32) -> Self {
        self.width = Some(width.max(0.0));
        self
    }

    /// Who draws the card's corners and outlines: the host by default.
    pub fn draw(mut self, draw: ChromeDraw) -> Self {
        self.draw = draw;
        self
    }

    /// Runs with the card's width and height whenever its layout gives it a new size: a host that places the card above the
    /// dock reads the height here.
    pub fn on_size(mut self, on_size: impl Into<EventHandler<(f32, f32)>>) -> Self {
        self.on_size = Some(on_size.into());
        self
    }

    /// What a screen reader says: "Workspace 2: Work".
    pub fn spoken(&self) -> String {
        crate::tr!(
            "ui-workspace-change-spoken",
            number = i64::from(self.number),
            name = self.name.clone()
        )
    }
}

impl Component for WorkspaceChangeCard {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let sized = self.on_size.clone();
        // The lines are as wide as the card's inside: a line that is not given a width is not cut short.
        let inner = (self.width.unwrap_or_else(|| Dim::DeskOsd.px())
            - 2.0 * space::POPUP_PAD.fixed_px())
        .max(0.0);
        let card = rect()
            .component("WorkspaceChangeCard")
            .a11y_role(AccessibilityRole::Label)
            .a11y_alt(self.spoken())
            .on_sized(move |event: Event<SizedEventData>| {
                if let Some(sized) = &sized {
                    sized.call((event.area.width(), event.area.height()));
                }
            })
            .tw(
                &tokens,
                &[
                    p(space::POPUP_PAD),
                    flex_col(),
                    gap(S1),
                    bg(paint(DeskPaint::Popup)),
                ],
            )
            .child(
                rect().width(Size::px(inner)).child(
                    NUMBER
                        .label(
                            &tokens,
                            crate::tr!(
                                "ui-workspace-change-number",
                                number = i64::from(self.number)
                            ),
                        )
                        .max_lines(1)
                        .text_overflow(TextOverflow::Ellipsis)
                        .width(Size::px(inner)),
                ),
            )
            .child(
                rect().width(Size::px(inner)).child(
                    DESK_HEADING
                        .label(&tokens, self.name.clone())
                        .max_lines(1)
                        .text_overflow(TextOverflow::Ellipsis)
                        .width(Size::px(inner)),
                ),
            );
        let card = match self.width {
            Some(width) => card.width(Size::px(width)),
            None => card.tw(&tokens, &[w(Dim::DeskOsd)]),
        };
        match self.draw {
            ChromeDraw::Host => card,
            ChromeDraw::Tree => card_frame(
                card.tw(&tokens, &[rounded_by(Radius::Overlay, 4.0)]),
                &tokens,
                Desk::SHELL_RADIUS,
            ),
        }
    }
}
