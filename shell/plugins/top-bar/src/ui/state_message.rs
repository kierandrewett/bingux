//! A message for a state of a popup (`StateMessage.qml`): a glyph (a spinner while loading), a title, an optional detail line and
//! an optional action.
//!
//! Standing for a whole panel it is centred and stacked; `compact`, for a message among other things, puts the glyph to the left
//! of left-aligned text.

use bingux_ui::desktop::{desk_button, desk_spinner, symbolic_icon};
use bingux_ui::embed::view::*;
use bingux_ui::style::{
    Align, DESK_CAPTION, DESK_TEXT, DESK_TEXT_STRONG, DeskPaint, IconSize, S1, S2, S3, TextSize,
    Tw, center, flex_col, flex_row, gap, items, w_full,
};
use bingux_ui::typography::{Ink, TextStyle};

use bingux_ui::surface::tokens_now;

/// How a message is coloured (`tone`): the glyph, and, for a compact neutral message, the title too. A danger title is the text
/// ink all the same.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    /// Nothing here, or still loading: the muted ink, and no glyph of its own.
    Neutral,
    Danger,
    Success,
}

impl Tone {
    /// The glyph the tone draws when the message names none (`displayedIcon`).
    fn glyph(self) -> Option<&'static str> {
        match self {
            Tone::Neutral => None,
            Tone::Danger => Some("dialog-error-symbolic"),
            Tone::Success => Some("object-select-symbolic"),
        }
    }

    /// `toneColor`.
    fn paint(self) -> DeskPaint {
        match self {
            Tone::Neutral => DeskPaint::Muted,
            Tone::Danger => DeskPaint::Danger,
            Tone::Success => DeskPaint::Success,
        }
    }
}

/// A message in the tone `tone`.
pub struct StateMessage {
    pub tone: Tone,
    /// Overrides the tone's glyph (`iconName`).
    pub icon: Option<&'static str>,
    /// A spinner instead of a glyph (`loading`).
    pub loading: bool,
    pub title: String,
    pub detail: String,
    /// The label of the button under the text and what it does.
    pub action: Option<(String, EventHandler<()>)>,
    pub compact: bool,
    /// Takes all the height it is given and centres the message in it.
    pub fill: bool,
}

impl StateMessage {
    pub fn new(tone: Tone, title: impl Into<String>) -> Self {
        Self {
            tone,
            icon: None,
            loading: false,
            title: title.into(),
            detail: String::new(),
            action: None,
            compact: false,
            fill: false,
        }
    }

    pub fn icon(mut self, icon: &'static str) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn loading(mut self) -> Self {
        self.loading = true;
        self
    }

    pub fn detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = detail.into();
        self
    }

    pub fn action(
        mut self,
        label: impl Into<String>,
        on_press: impl Into<EventHandler<()>>,
    ) -> Self {
        self.action = Some((label.into(), on_press.into()));
        self
    }

    pub fn compact(mut self) -> Self {
        self.compact = true;
        self
    }

    pub fn fill(mut self) -> Self {
        self.fill = true;
        self
    }

    pub fn into_element(self) -> Element {
        let tokens = tokens_now();
        let ink = self.tone.paint();
        let glyph: Option<Element> = if self.loading {
            // `PreviewSpinner`: as big as the glyph's box, 16 px in a compact message and 28 px in one that stands for a panel.
            Some(
                desk_spinner()
                    .size(if self.compact { 16.0 } else { 28.0 })
                    .ink(ink)
                    .into_element(),
            )
        } else {
            self.icon.or(self.tone.glyph()).map(|name| {
                symbolic_icon(name)
                    .size(if self.compact {
                        IconSize::Control
                    } else {
                        IconSize::Large
                    })
                    .colour(ink.color(&tokens))
                    .into_element()
            })
        };
        // `titleColor`: a compact neutral title is muted; every other is the text ink. Compact, the title is
        // `Theme.fontSmall + 1` regular; stacked it is `Theme.fontSize` semibold.
        let title_style = if self.compact {
            TextStyle {
                size: TextSize::Sm,
                ink: Ink::Desk(if self.tone == Tone::Neutral {
                    DeskPaint::Muted
                } else {
                    DeskPaint::Text
                }),
                ..DESK_TEXT
            }
        } else {
            TextStyle {
                ink: Ink::Desk(DeskPaint::Text),
                ..DESK_TEXT_STRONG
            }
        };
        let mut text = rect()
            .tw(&tokens, &[flex_col(), gap(S1)])
            .width(if self.compact {
                Size::flex(1.0)
            } else {
                Size::fill()
            })
            .cross_align(if self.compact {
                Alignment::Start
            } else {
                Alignment::Center
            });
        if !self.title.is_empty() {
            text = text.child(title_style.paragraph(&tokens, self.title.clone()));
        }
        if !self.detail.is_empty() {
            text = text.child(DESK_CAPTION.paragraph(&tokens, self.detail.clone()));
        }
        if let Some((label, on_press)) = self.action {
            text = text.child(
                rect()
                    .padding((S1.fixed_px(), 0.0, 0.0, 0.0))
                    .child(desk_button(label, on_press)),
            );
        }
        let inset = if self.compact { S3.fixed_px() } else { 20.0 };
        let body = if self.compact {
            rect()
                .tw(
                    &tokens,
                    &[flex_row(), items(Align::Start), gap(S2), w_full()],
                )
                .maybe_child(glyph)
                .child(text)
        } else {
            rect()
                .tw(
                    &tokens,
                    &[flex_col(), items(Align::Center), gap(S2), w_full()],
                )
                .maybe_child(glyph)
                .child(text)
        };
        let outer = rect().width(Size::fill()).padding(inset).child(body);
        if self.fill {
            rect()
                .tw(&tokens, &[center()])
                .width(Size::fill())
                .height(Size::flex(1.0))
                .child(outer)
                .into_element()
        } else {
            outer.into_element()
        }
    }
}
