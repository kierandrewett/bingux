//! A message for a state of a popup or a list: `StateMessage.qml`, in its compact form.
//!
//! A 16 px glyph at the left and left-aligned text beside it: a 13 px title (muted when the message is neutral, the text
//! colour otherwise), an optional 12 px muted detail and an optional button, 12 px inside all round. It stands for "nothing
//! here", "that failed" and "some of it failed" inside a list or under a field, and it is the same wherever it appears.

use freya::prelude::*;

use crate::component::ComponentName;

use super::control::desk_button;
use super::paint;
use super::symbolic::symbolic_icon;
use crate::style::desktop::DESK_CAPTION;
use crate::style::*;
use crate::surface::use_tokens;
use crate::typography::{Ink, TextStyle};

/// How a message is coloured (`StateMessage.tone`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StateTone {
    /// Empty, nothing to report: the glyph is muted, so is the title.
    Neutral,
    /// Something is missing or only partly worked: the glyph is the warning colour.
    Warning,
    /// It failed: the glyph is the danger colour.
    Danger,
}

impl StateTone {
    fn paint(self) -> DeskPaint {
        match self {
            StateTone::Neutral => DeskPaint::Muted,
            StateTone::Warning => DeskPaint::Warning,
            StateTone::Danger => DeskPaint::Danger,
        }
    }
}

/// The inset of the message from its box, `Theme.padding` (12).
pub const STATE_MESSAGE_INSET: f32 = 12.0;

/// The title: 13 px, `Theme.fontSmall + 1`.
const TITLE: TextStyle = TextStyle {
    size: TextSize::Sm,
    ..crate::style::desktop::DESK_TEXT
};

/// A compact message in `tone` with a glyph (a symbolic icon by name) and a title.
pub fn state_message(
    tone: StateTone,
    icon: impl Into<String>,
    title: impl Into<String>,
) -> StateMessage {
    StateMessage {
        tone,
        icon: icon.into(),
        title: title.into(),
        detail: String::new(),
        action: None,
    }
}

/// See [`state_message`].
#[derive(PartialEq)]
pub struct StateMessage {
    tone: StateTone,
    icon: String,
    title: String,
    detail: String,
    action: Option<(String, EventHandler<()>)>,
}

impl StateMessage {
    /// A line of muted detail under the title.
    pub fn detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = detail.into();
        self
    }

    /// A button under the text, such as "Try again".
    pub fn action(
        mut self,
        label: impl Into<String>,
        on_press: impl Into<EventHandler<()>>,
    ) -> Self {
        self.action = Some((label.into(), on_press.into()));
        self
    }

    /// The height the message takes with `lines` lines of title and no detail or button: the text's own height and the
    /// inset twice. A host sizes a card with it before the message is drawn.
    pub fn bare_height() -> f32 {
        TITLE.size.px() * TITLE.leading + STATE_MESSAGE_INSET * 2.0
    }
}

impl Component for StateMessage {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let title_ink = if self.tone == StateTone::Neutral {
            DeskPaint::Muted
        } else {
            DeskPaint::Text
        };
        let mut text = rect()
            .component("StateMessage")
            .width(Size::flex(1.0))
            .tw(&tokens, &[flex_col(), gap(S1)])
            .child(
                TITLE
                    .in_ink(Ink::Desk(title_ink))
                    .paragraph(&tokens, self.title.clone()),
            );
        if !self.detail.is_empty() {
            text = text.child(DESK_CAPTION.paragraph(&tokens, self.detail.clone()));
        }
        if let Some((label, on_press)) = &self.action {
            text = text.child(
                rect()
                    .tw(&tokens, &[mt(S1)])
                    .child(desk_button(label.clone(), on_press.clone())),
            );
        }
        rect()
            .width(Size::fill())
            .tw(
                &tokens,
                &[
                    p(Space::new(STATE_MESSAGE_INSET, STATE_MESSAGE_INSET)),
                    flex_row(),
                    gap(S2),
                ],
            )
            .child(
                rect().child(
                    symbolic_icon(self.icon.clone())
                        .paint(paint(self.tone.paint()))
                        .size(IconSize::Control),
                ),
            )
            .child(text)
    }
}
