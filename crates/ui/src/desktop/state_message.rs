//! A message for a state of a popup or a list: `StateMessage.qml`.
//!
//! The one treatment of "nothing here", "still loading" and "that failed", wherever it appears. Its default is the compact
//! form: a 16 px glyph at the left and left-aligned text beside it, a 13 px title (muted when the message is neutral, the text
//! colour otherwise), an optional 12 px muted detail and an optional button, 12 px inside all round, for a message inside a
//! list or under a field. [`StateMessage::stacked`] is the QML's default form: the glyph (28 px) above centred text, a 14 px
//! semibold title, 20 px inside all round, for a message that stands in for a whole page. [`StateMessage::loading`] puts a
//! spinner in place of the glyph in either form, and [`StateMessage::fill`] centres the message in the height it is given.

use freya::prelude::*;

use crate::component::ComponentName;

use super::control::desk_button;
use super::paint;
use super::symbolic::symbolic_icon;
use crate::controls::{SpinnerSize, spinner};
use crate::style::desktop::DESK_CAPTION;
use crate::style::*;
use crate::surface::use_tokens;
use crate::typography::{Ink, TextStyle};

/// How a message is coloured (`StateMessage.tone`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StateTone {
    /// Empty, nothing to report: the glyph is muted, so is the compact title.
    Neutral,
    /// Something is missing or only partly worked: the glyph is the warning colour.
    Warning,
    /// It failed: the glyph is the danger colour.
    Danger,
    /// It worked: the glyph is the success colour.
    Success,
}

impl StateTone {
    fn paint(self) -> DeskPaint {
        match self {
            StateTone::Neutral => DeskPaint::Muted,
            StateTone::Warning => DeskPaint::Warning,
            StateTone::Danger => DeskPaint::Danger,
            StateTone::Success => DeskPaint::Success,
        }
    }
}

/// The inset of the compact message from its box, `Theme.padding` (12).
pub const STATE_MESSAGE_INSET: f32 = 12.0;

/// The inset of the stacked message from its box (`StateMessage.qml`: 20).
const STACKED_INSET: f32 = 20.0;

/// The compact title: 13 px, `Theme.fontSmall + 1`.
const TITLE: TextStyle = TextStyle {
    size: TextSize::Sm,
    ..crate::style::desktop::DESK_TEXT
};

/// The stacked title: 14 px semibold.
const STACKED_TITLE: TextStyle = crate::style::desktop::DESK_TEXT_STRONG;

/// A compact message in `tone` with a glyph (a symbolic icon by name, none when the name is empty) and a title.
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
        loading: false,
        stacked: false,
        fill: false,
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
    loading: bool,
    stacked: bool,
    fill: bool,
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

    /// A spinner in place of the glyph.
    pub fn loading(mut self) -> Self {
        self.loading = true;
        self
    }

    /// The QML's default form, for a message that stands for a whole page: the glyph above centred text.
    pub fn stacked(mut self) -> Self {
        self.stacked = true;
        self
    }

    /// Takes all the height it is given and centres the message in it.
    pub fn fill(mut self) -> Self {
        self.fill = true;
        self
    }

    /// The height the compact message takes with one line of title and no detail or button: the text's own height and the
    /// inset twice. A host sizes a card with it before the message is drawn, so it is the regular density's, which the
    /// desktop pins, and asks no component tree for the size class.
    pub fn bare_height() -> f32 {
        TITLE.line_at(TITLE.size.px_in(SizeClass::Regular)) + STATE_MESSAGE_INSET * 2.0
    }

    /// What a line of detail adds to a compact message: the gap above it and its own line.
    pub fn detail_height() -> f32 {
        S1.px() + DESK_CAPTION.line()
    }
}

impl Component for StateMessage {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let stacked = self.stacked;
        let title_style = if stacked { STACKED_TITLE } else { TITLE };
        let title_ink = if self.tone == StateTone::Neutral && !stacked {
            DeskPaint::Muted
        } else {
            DeskPaint::Text
        };
        let align = if stacked {
            TextAlign::Center
        } else {
            TextAlign::Left
        };
        let mut text = rect()
            .width(Size::flex(1.0))
            .tw(&tokens, &[flex_col(), gap(S1)])
            .child(
                title_style
                    .in_ink(Ink::Desk(title_ink))
                    .paragraph(&tokens, self.title.clone())
                    .text_align(align)
                    .width(Size::fill()),
            );
        if !self.detail.is_empty() {
            text = text.child(
                DESK_CAPTION
                    .paragraph(&tokens, self.detail.clone())
                    .text_align(align)
                    .width(Size::fill()),
            );
        }
        if let Some((label, on_press)) = &self.action {
            text = text.child(
                rect()
                    .tw(&tokens, &[mt(S1)])
                    .maybe(stacked, |it| it.tw(&tokens, &[items(Align::Center)]))
                    .child(desk_button(label.clone(), on_press.clone())),
            );
        }
        let side = if stacked { 28.0 } else { 16.0 };
        let glyph: Option<Element> = if self.loading {
            let inner = spinner(if stacked {
                SpinnerSize::Large
            } else {
                SpinnerSize::Small
            });
            Some(
                rect()
                    .width(Size::px(side))
                    .height(Size::px(side))
                    .tw(&tokens, &[center()])
                    .child(inner)
                    .into_element(),
            )
        } else if !self.icon.is_empty() {
            let icon = symbolic_icon(self.icon.clone())
                .paint(paint(self.tone.paint()))
                .size(if stacked {
                    IconSize::Large
                } else {
                    IconSize::Control
                });
            Some(if stacked {
                rect()
                    .width(Size::px(side))
                    .height(Size::px(side))
                    .tw(&tokens, &[center()])
                    .child(icon)
                    .into_element()
            } else {
                rect().child(icon).into_element()
            })
        } else {
            None
        };
        let inset = if stacked {
            STACKED_INSET
        } else {
            STATE_MESSAGE_INSET
        };
        let layout = if stacked {
            rect()
                .width(Size::fill())
                .tw(&tokens, &[flex_col(), items(Align::Center), gap(S2)])
                .maybe_child(glyph)
                .child(text)
        } else {
            rect()
                .tw(&tokens, &[flex_row(), gap(S2)])
                .width(Size::fill())
                .maybe_child(glyph)
                .child(text)
        };
        let accessible = if self.detail.is_empty() {
            self.title.clone()
        } else {
            format!("{}. {}", self.title, self.detail)
        };
        rect()
            .component("StateMessage")
            .a11y_role(if self.tone == StateTone::Danger {
                AccessibilityRole::Alert
            } else {
                AccessibilityRole::Label
            })
            .a11y_alt(accessible)
            .width(Size::fill())
            .maybe(self.fill, |it| {
                it.height(Size::fill())
                    .tw(&tokens, &[justify(Align::Center)])
            })
            .tw(&tokens, &[p(Space::new(inset, inset))])
            .child(layout)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A host sizes its card before it has a component tree (the plugin thread has no Freya context), so asking for the
    /// heights must not need one: a title at 13 px is a 16 px line and a detail at 12 px a 15 px line under a 4 px gap.
    #[test]
    fn the_heights_a_host_asks_for_need_no_component_tree() {
        assert_eq!(
            StateMessage::bare_height(),
            16.0 + 2.0 * STATE_MESSAGE_INSET
        );
        assert_eq!(StateMessage::detail_height(), 4.0 + 15.0);
    }
}
