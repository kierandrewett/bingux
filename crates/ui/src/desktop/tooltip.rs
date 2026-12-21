//! The desktop's tooltip bubble: `TooltipBubble.qml`, with the placement of `BarTooltip.qml`.
//!
//! The bubble is a dark glass card, as every desktop surface is: a 12 px corner, the surface
//! [`DeskPaint::TooltipSurface`] and a 1 px [`DeskPaint::TooltipOutline`] edge, the text 12 px
//! from its sides and 10 px from the top and bottom, up to 320 px wide. It holds a line of
//! text, optionally rows of detail (an application's icon, a label and a value) and a hint
//! under them. It fades and scales in from 96 % in 160 ms along out cubic.
//!
//! When it appears is the host's: after 500 ms of rest, at once while another tooltip is up or
//! was a second ago ([`Desk::TOOLTIP_DELAY_MS`], [`Desk::TOOLTIP_COOLDOWN_MS`]). The host
//! gets the anchor from [`crate::desktop::DeskIconButton::on_hover`] and places the bubble
//! with [`AnchorRect::tooltip_position`].

use freya::prelude::*;

use crate::component::ComponentName;

use super::paint;
use crate::app_icon::app_icon;
use crate::controls::text_width;
use crate::motion::use_tween_with;
use crate::style::desktop::space;
use crate::style::*;
use crate::surface::use_tokens;
use crate::typography::{Ink, TextStyle};

/// A control's box in the coordinates of the surface it is drawn on.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AnchorRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl AnchorRect {
    pub(crate) fn of(area: &Area) -> Self {
        Self {
            x: area.min_x(),
            y: area.min_y(),
            width: area.width(),
            height: area.height(),
        }
    }

    /// Where the top left corner of a bubble `bubble` big goes under this anchor, on a surface
    /// `surface` big (`BarTooltip.qml:88-89`): centred under the anchor, 8 px below it, and kept
    /// 8 px from every edge of the surface.
    pub fn tooltip_position(&self, bubble: (f32, f32), surface: (f32, f32)) -> (f32, f32) {
        let gap = S2.fixed_px();
        let centre = self.x + self.width / 2.0;
        let x = (centre - bubble.0 / 2.0)
            .min(surface.0 - bubble.0 - gap)
            .max(gap);
        let y = (self.y + self.height + gap)
            .min(surface.1 - bubble.1 - gap)
            .max(gap);
        (x, y)
    }

    /// Where the top left corner of a bubble goes over this anchor: centred, 3 px clear of its top edge (a tooltip hung on a row
    /// of a list), kept 8 px from the edges of the surface. With no room above it goes under the anchor the same way.
    pub fn tooltip_position_above(&self, bubble: (f32, f32), surface: (f32, f32)) -> (f32, f32) {
        const CLEAR: f32 = 3.0;
        let edge = S2.fixed_px();
        let centre = self.x + self.width / 2.0;
        let x = (centre - bubble.0 / 2.0)
            .min(surface.0 - bubble.0 - edge)
            .max(edge);
        let over = self.y - CLEAR - bubble.1;
        let y = if over >= edge {
            over
        } else {
            (self.y + self.height + CLEAR)
                .min(surface.1 - bubble.1 - edge)
                .max(edge)
        };
        (x, y)
    }
}

/// One row of a tooltip's detail list: what an audio device, a window or a process is.
#[derive(Clone, Debug, PartialEq)]
pub struct TooltipDetail {
    /// The icon name of an application, drawn 20 px in full colour; none leaves no room for it.
    pub icon: Option<String>,
    /// The first line, semibold.
    pub label: String,
    /// The second line, muted and 12 px.
    pub value: String,
}

/// A tooltip bubble showing `text`.
pub fn tooltip_bubble(text: impl Into<String>) -> TooltipBubble {
    TooltipBubble {
        text: text.into(),
        supporting: String::new(),
        details: Vec::new(),
        max_width: Dim::DeskTooltipMax.px(),
        wrap: true,
        shown: true,
    }
}

/// See [`tooltip_bubble`].
#[derive(Clone, PartialEq)]
pub struct TooltipBubble {
    text: String,
    supporting: String,
    details: Vec<TooltipDetail>,
    max_width: f32,
    wrap: bool,
    shown: bool,
}

impl TooltipBubble {
    /// The hint under the text and the details: 12 px, muted, wrapping.
    pub fn supporting(mut self, text: impl Into<String>) -> Self {
        self.supporting = text.into();
        self
    }

    pub fn details(mut self, details: impl IntoIterator<Item = TooltipDetail>) -> Self {
        self.details = details.into_iter().collect();
        self
    }

    /// One line, cut with an ellipsis, instead of wrapping (`wrapText: false`).
    pub fn single_line(mut self) -> Self {
        self.wrap = false;
        self
    }

    /// The widest the bubble gets: [`Dim::DeskTooltipMax`] by default.
    pub fn max_width(mut self, max_width: Dim) -> Self {
        self.max_width = max_width.px();
        self
    }

    /// The widest the bubble gets, in logical pixels, for a bubble that holds a long line such as a command line.
    pub fn max_width_px(mut self, max_width: f32) -> Self {
        self.max_width = max_width;
        self
    }

    /// Whether the bubble is up. It fades and scales in when this turns true and out when it
    /// turns false, and is mounted either way until its host removes it.
    pub fn shown(mut self, shown: bool) -> Self {
        self.shown = shown;
        self
    }
}

/// The line height of a tooltip's text: `lineHeight: 1.1` on the natural height of the face.
const LEADING: f32 = 1.33;

impl Component for TooltipBubble {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        let motion = DeskMotion::Tooltip;
        let progress = use_tween_with(
            0.0,
            if self.shown { 1.0 } else { 0.0 },
            motion.duration(&tokens),
            motion.curve().function(),
        );
        let scale = Desk::TOOLTIP_HIDDEN_SCALE + (1.0 - Desk::TOOLTIP_HIDDEN_SCALE) * progress;
        let ink = Ink::Desk(DeskPaint::TooltipInk);
        let body = TextStyle {
            leading: LEADING,
            ink,
            ..DESK_TEXT
        };
        let hint = TextStyle {
            ink: Ink::Desk(DeskPaint::TooltipMuted),
            ..DESK_CAPTION
        };

        let text: Element = if self.wrap {
            body.paragraph(&tokens, self.text.clone()).into_element()
        } else {
            body.label(&tokens, self.text.clone())
                .max_lines(1)
                .text_overflow(TextOverflow::Ellipsis)
                .into_element()
        };
        let rows = self.details.iter().map(|detail| {
            rect()
                .tw(
                    &tokens,
                    &[
                        flex_row(),
                        items(Align::Start),
                        gap(space::TIP_GAP),
                        w_full(),
                    ],
                )
                .maybe_child(
                    detail
                        .icon
                        .clone()
                        .map(|name| app_icon(name, IconSize::AppSmall).into_element()),
                )
                .child(
                    rect()
                        .tw(&tokens, &[flex_col(), gap(S0_5), w_flex()])
                        .child(
                            TextStyle {
                                ink,
                                ..DESK_TEXT_STRONG
                            }
                            .label(&tokens, detail.label.clone())
                            .max_lines(1)
                            .text_overflow(TextOverflow::Ellipsis),
                        )
                        .child(
                            hint.label(&tokens, detail.value.clone())
                                .max_lines(1)
                                .text_overflow(TextOverflow::Ellipsis),
                        ),
                )
                .into_element()
        });
        // The bubble is as wide as its longest line, up to the most it may be: a wrapping paragraph left to the layout would be
        // as narrow as the heading above it.
        let detail_width = self
            .details
            .iter()
            .map(|detail| {
                let icon = if detail.icon.is_some() {
                    IconSize::AppSmall.px() + space::TIP_GAP.px()
                } else {
                    0.0
                };
                icon + text_width(
                    &detail.label,
                    TextStyle {
                        ink,
                        ..DESK_TEXT_STRONG
                    },
                )
                .max(text_width(&detail.value, hint))
            })
            .fold(0.0_f32, f32::max);
        // A line break in the text starts a new line: the bubble is as wide as the longest of them.
        let lines = self
            .text
            .lines()
            .map(|line| text_width(line, body))
            .fold(0.0_f32, f32::max)
            .max(text_width(&self.supporting, hint))
            .max(detail_width);
        let width = (lines.ceil() + 2.0 * space::TIP_X.px()).min(self.max_width);
        rect()
            .component("TooltipBubble")
            .width(Size::px(width))
            .tw(
                &tokens,
                &[
                    px(space::TIP_X),
                    py(space::TIP_Y),
                    flex_col(),
                    gap(space::TIP_GAP),
                    rounded(Radius::Control),
                    bg(paint(DeskPaint::TooltipSurface)),
                    border(Line::Edge(paint(DeskPaint::TooltipOutline))),
                ],
            )
            .opacity(progress)
            .scale(scale)
            .child(text)
            .children(rows)
            .maybe_child((!self.supporting.is_empty()).then(|| {
                hint.paragraph(&tokens, self.supporting.clone())
                    .into_element()
            }))
    }
}
