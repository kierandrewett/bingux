//! The display label: `IdentifySurface.qml`.
//!
//! A large number over the connector's name on a card, drawn in the middle of an output so a person
//! can tell which screen is which. The card is sized by its content: 20 px of padding round a 96 px
//! number and a 16 px name 4 px under it.

use freya::prelude::*;

use super::{ChromeDraw, paint};
use crate::component::ComponentName;
use crate::style::desktop::{DESK_TEXT, DESK_TEXT_STRONG, card_frame, space};
use crate::style::*;
use crate::surface::use_tokens;
use crate::typography::{Ink, TextStyle};

/// The number's style: `Theme.fontDisplay` at the semibold weight with tabular figures
/// (`IdentifySurface.qml:274-282`).
const NUMBER: TextStyle = TextStyle {
    size: TextSize::Banner,
    tabular: true,
    ..DESK_TEXT_STRONG
};

/// The connector's name: the heading's size, regular, in the muted colour (`IdentifySurface.qml:266-272`).
const NAME: TextStyle = TextStyle {
    size: TextSize::Lg,
    ink: Ink::Desk(DeskPaint::Muted),
    ..DESK_TEXT
};

/// The room an output keeps clear of the card at each side (`Theme.osdPadding`,
/// `IdentifySurface.qml:246`).
pub const LABEL_MARGIN: f32 = 16.0;

/// A label for the display `number` whose connector is `name`.
pub fn display_label(number: u32, name: impl Into<String>) -> DisplayLabel {
    DisplayLabel {
        number,
        name: name.into(),
        accessible: String::new(),
        draw: ChromeDraw::Host,
        on_size: None,
    }
}

/// See [`display_label`].
#[derive(PartialEq)]
pub struct DisplayLabel {
    number: u32,
    name: String,
    accessible: String,
    draw: ChromeDraw,
    on_size: Option<EventHandler<(f32, f32)>>,
}

impl DisplayLabel {
    /// Who draws the card's corners and outlines: the host by default.
    pub fn draw(mut self, draw: ChromeDraw) -> Self {
        self.draw = draw;
        self
    }

    /// What a screen reader says of the label, in the caller's words: the number and the name alone say
    /// little.
    pub fn accessible_name(mut self, name: impl Into<String>) -> Self {
        self.accessible = name.into();
        self
    }

    /// Runs with the card's width and height whenever its layout gives it a new size: a host that centres the card reads it
    /// here, as the width depends on the connector's name.
    pub fn on_size(mut self, on_size: impl Into<EventHandler<(f32, f32)>>) -> Self {
        self.on_size = Some(on_size.into());
        self
    }
}

impl Component for DisplayLabel {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let sized = self.on_size.clone();
        let card = rect()
            .component("DisplayLabel")
            .a11y_role(AccessibilityRole::Label)
            .a11y_alt(self.accessible.clone())
            .on_sized(move |event: Event<SizedEventData>| {
                if let Some(sized) = &sized {
                    sized.call((event.area.width(), event.area.height()));
                }
            })
            .tw(
                &tokens,
                &[
                    p(space::PAD_LARGE),
                    flex_col(),
                    items(Align::Center),
                    gap(S1),
                    bg(paint(DeskPaint::Popup)),
                ],
            )
            .child(NUMBER.label(&tokens, self.number.to_string()).max_lines(1))
            .child(NAME.label(&tokens, self.name.clone()).max_lines(1));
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
