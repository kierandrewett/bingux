//! The type ramp: every text style Bingux UI uses, named by its job.
//!
//! A style is a size, a weight, an ink (the token that colours it), a line
//! height and, for a few, tracking or tabular figures. Sizes step by about
//! 1.25x or more (11, 12, 14, 18, 24, 36), and each level differs from the
//! next in at least two of size, weight and ink, so the hierarchy reads at
//! a glance: page title, group title, row title, subtitle.
//!
//! Pages use these names and never pick a size and weight of their own.
//! `scripts/ui-lint.py` checks the sizes; the weights are chosen here.

use freya::prelude::*;

use crate::style::*;
use crate::surface::use_tokens;
use crate::theme::Tokens;

/// Line heights of the apps' ramp, as a multiple of the font size. Large text sits tighter;
/// small text opens up so it reads easily.
const LEADING_TIGHT: Leading = Leading::Size(1.1);
const LEADING: Leading = Leading::Size(1.3);
const LEADING_LOOSE: Leading = Leading::Size(1.45);

/// How far apart the lines of a style are.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Leading {
    /// A multiple of the font size: the apps' ramp, where a line is `size * multiple` whatever the face.
    Size(f32),
    /// A multiple of the face's natural line, as a QML `Text` sets it: `Natural(1.0)` is the height Qt gives a line of the
    /// face at that size and `Natural(1.2)` is QML's `lineHeight: 1.2`. The natural line comes from the face's metrics by
    /// Qt's rule ([`crate::line_height`]); the desktop's styles use it, so their text stands where the QML shell's does.
    Natural(f32),
}

impl Leading {
    /// The face's own line, with no spacing added: a QML `Text` with the default `lineHeight`.
    pub const NATURAL: Self = Self::Natural(1.0);

    /// `factor` times as far apart.
    pub const fn scaled(self, factor: f32) -> Self {
        match self {
            Self::Size(multiple) => Self::Size(multiple * factor),
            Self::Natural(multiple) => Self::Natural(multiple * factor),
        }
    }

    /// The height of one line at `px` of the sans face, or of the monospace one.
    pub fn height(self, px: f32, mono: bool) -> f32 {
        match self {
            Self::Size(multiple) => px * multiple,
            Self::Natural(multiple) => crate::line_height::natural_line(px, mono) * multiple,
        }
    }

    /// [`Self::height`] as a multiple of `px`: what the text engine takes as a line height. A multiple of the size is
    /// returned as it was written, not through a division.
    pub fn multiple(self, px: f32, mono: bool) -> f32 {
        match self {
            Self::Size(multiple) => multiple,
            Self::Natural(_) if px > 0.0 => self.height(px, mono) / px,
            Self::Natural(multiple) => multiple,
        }
    }
}

/// Letter spacing for small capitals, in px.
const TRACKING_OVERLINE: f32 = 0.6;

/// The colour of a text style, as a token.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ink {
    /// Primary text: titles, row names, body.
    Text,
    /// Secondary text: subtitles, captions, read-only values.
    Muted,
    /// The accent: badges and links.
    Accent,
    /// Errors and destructive actions.
    Danger,
    /// Text on an accent fill.
    OnAccent,
    /// Text on a danger, success or warning fill, and on the floating
    /// surface of a tooltip or toast.
    OnDanger,
    OnSuccess,
    OnWarning,
    OnFloating,
    /// Errors on the floating surface.
    DangerOnFloating,
    Success,
    Warning,
    /// Text and icons on the fill of a banner or toast of this kind.
    Notice(crate::theme::BannerKind),
    /// A desktop colour used as text: the shell's text, muted and status inks.
    Desk(crate::style::DeskPaint),
}

impl Ink {
    pub fn color(self, tokens: &Tokens) -> Color {
        match self {
            Ink::Text => tokens.text,
            Ink::Muted => tokens.muted,
            Ink::Accent => tokens.accent_ink,
            Ink::Danger => tokens.danger_ink,
            Ink::OnAccent => tokens.on_accent,
            Ink::OnDanger => tokens.on_danger,
            Ink::OnSuccess => tokens.on_success,
            Ink::OnWarning => tokens.on_warning,
            Ink::OnFloating => tokens.on_floating,
            Ink::DangerOnFloating => tokens.danger_on_floating,
            Ink::Success => tokens.success_ink,
            Ink::Warning => tokens.warning_ink,
            Ink::Notice(kind) => tokens.notice(kind).ink,
            Ink::Desk(paint) => paint.color(tokens),
        }
    }
}

/// One step of the ramp. To tint a step, use [`TextStyle::in_ink`] rather
/// than inventing a new size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextStyle {
    pub size: TextSize,
    pub weight: FontWeight,
    pub ink: Ink,
    /// The distance between lines: a multiple of `size`, or of the face's natural line ([`Leading`]).
    pub leading: Leading,
    /// Extra space between letters, in px.
    pub tracking: f32,
    /// Digits share one width, so a changing number does not shift the text.
    pub tabular: bool,
    /// The monospace face: markup, attribute names and values, code.
    pub mono: bool,
}

impl TextStyle {
    /// The height of one line of this style at its own size (see [`Leading`]).
    pub fn line(self) -> f32 {
        self.line_at(self.size.px())
    }

    /// The height of one line of this style at the font size `px`: a view that scales its text, or reads another size class.
    pub fn line_at(self, px: f32) -> f32 {
        self.leading.height(px, self.mono)
    }

    /// How far the baseline is below the top of a natural line of this style at its own size: the face's ascent (see
    /// [`crate::line_height`]). Text of two sizes shares a baseline when their tops are this far apart.
    pub fn ascent(self) -> f32 {
        crate::line_height::natural_ascent(self.size.px(), self.mono)
    }

    /// The line height at `px` as a multiple of `px`, which is what the text engine takes for a label's `line_height`.
    pub fn leading_at(self, px: f32) -> f32 {
        self.leading.multiple(px, self.mono)
    }

    /// The same style in another colour.
    pub const fn in_ink(self, ink: Ink) -> Self {
        Self { ink, ..self }
    }

    /// The same style with its lines `factor` times as far apart: what a proportional `lineHeight` does in QML
    /// (`lineHeight: 1.2` is `line_spacing(1.2)`). A desktop style multiplies the face's natural line, as QML does; a style
    /// of the apps' ramp multiplies its multiple of the size.
    pub const fn line_spacing(self, factor: f32) -> Self {
        Self {
            leading: self.leading.scaled(factor),
            ..self
        }
    }

    /// The same style at the regular weight.
    pub const fn regular(self) -> Self {
        Self {
            weight: FontWeight::NORMAL,
            ..self
        }
    }

    /// The same style at the medium weight (500).
    pub const fn medium(self) -> Self {
        Self {
            weight: FontWeight::MEDIUM,
            ..self
        }
    }

    /// The same style at the semibold weight (600).
    pub const fn semibold(self) -> Self {
        Self {
            weight: FontWeight::SEMI_BOLD,
            ..self
        }
    }

    /// The same style at the bold weight (700).
    pub const fn bold(self) -> Self {
        Self {
            weight: FontWeight::BOLD,
            ..self
        }
    }

    /// A single line in this style. Long text is cut by the caller with
    /// `max_lines` and `text_overflow`.
    pub fn label(self, tokens: &Tokens, text: impl Into<String>) -> Label {
        self.label_in_color(self.ink.color(tokens), text.into())
    }

    /// [`Self::label`] with the font size scaled by `scale`, rounded to the
    /// nearest quarter pixel. The line follows the scaled size (see [`Leading`]); tracking stays as it is. A view
    /// that zooms its text uses this.
    pub fn label_scaled(self, tokens: &Tokens, text: impl Into<String>, scale: f32) -> Label {
        let size = (self.size.px() * scale * 4.0).round() / 4.0;
        self.label(tokens, text)
            .font_size(size)
            .line_height(self.leading_at(size))
    }

    /// A span in this style with the font size scaled by `scale`, rounded to the nearest quarter pixel as
    /// [`Self::label_scaled`] does: the runs of a view that zooms its text.
    pub fn span_scaled(
        self,
        tokens: &Tokens,
        text: impl Into<String>,
        scale: f32,
    ) -> Span<'static> {
        let size = (self.size.px() * scale * 4.0).round() / 4.0;
        self.span(tokens, text).font_size(size)
    }

    /// A paragraph in this style at `scale` with no text, for a view that adds the runs itself
    /// ([`Self::span_scaled`]) and hangs its own handlers and highlights on the paragraph.
    pub fn bare_paragraph(self, tokens: &Tokens, scale: f32) -> Paragraph {
        self.scale_paragraph(self.paragraph_base(tokens), scale)
    }

    /// A paragraph of this style with the font size scaled by `scale`,
    /// rounded to the nearest quarter pixel, as [`Self::label_scaled`] does.
    pub fn scale_paragraph(self, paragraph: Paragraph, scale: f32) -> Paragraph {
        let size = (self.size.px() * scale * 4.0).round() / 4.0;
        paragraph.font_size(size).line_height(self.leading_at(size))
    }

    /// A single line in this style, coloured by a surface paint rather than
    /// an ink. Developer markup uses it for its syntax colours.
    pub fn label_in_paint(self, tokens: &Tokens, text: impl Into<String>, paint: Paint) -> Label {
        self.label_in_color(paint.color(tokens), text.into())
    }

    /// [`Self::label`] painted with `fill`, a gradient, instead of the ink: a
    /// line whose end fades out ([`fade_text`](crate::controls::fade_text)).
    pub fn label_filled(
        self,
        tokens: &Tokens,
        text: impl Into<String>,
        fill: impl Into<Fill>,
    ) -> Label {
        self.label(tokens, text).color(fill)
    }

    fn label_in_color(self, color: Color, text: String) -> Label {
        let label = label()
            .text(crate::stress::localised(text))
            .color(color)
            .font_size(self.size.px())
            .font_weight(self.weight)
            .line_height(self.leading_at(self.size.px()))
            .letter_spacing(self.tracking);
        let label = if self.mono {
            label.font_family(mono_family())
        } else {
            label
        };
        if self.tabular {
            label.font_tabular()
        } else {
            label
        }
    }

    /// Text in this style that wraps onto as many lines as it needs.
    pub fn paragraph(self, tokens: &Tokens, text: impl Into<String>) -> Paragraph {
        // A span, not a child: paragraph highlights (search marks) are only
        // painted for the paragraph's own spans.
        self.paragraph_base(tokens)
            .span(crate::stress::localised(text.into()))
    }

    /// [`Self::paragraph`] painted in `colour`, one the caller worked out from the tokens (the ink of a button's tone)
    /// and no [`Ink`] names.
    pub fn paragraph_filled(
        self,
        tokens: &Tokens,
        text: impl Into<String>,
        colour: Color,
    ) -> Paragraph {
        self.paragraph(tokens, text).color(colour)
    }

    /// A paragraph of runs in different inks: a line of code with its
    /// keywords and strings coloured, a sentence with one word in the accent.
    /// Each run is `(ink, text)`; the paragraph's own style is this one.
    pub fn runs(self, tokens: &Tokens, runs: impl IntoIterator<Item = (Ink, String)>) -> Paragraph {
        runs.into_iter()
            .fold(self.paragraph_base(tokens), |paragraph, (ink, text)| {
                paragraph.span(self.in_ink(ink).span(tokens, text))
            })
    }

    /// A paragraph of runs that each have a style of their own, such as a search result's title with its
    /// matches in bold: the paragraph's own style is this one and every run is drawn in the style it
    /// comes with.
    pub fn styled_runs(
        self,
        tokens: &Tokens,
        runs: impl IntoIterator<Item = (TextStyle, String)>,
    ) -> Paragraph {
        runs.into_iter()
            .fold(self.paragraph_base(tokens), |paragraph, (style, text)| {
                paragraph.span(style.span(tokens, text))
            })
    }

    fn paragraph_base(self, tokens: &Tokens) -> Paragraph {
        let paragraph = paragraph()
            .color(self.ink.color(tokens))
            .font_size(self.size.px())
            .font_weight(self.weight)
            .line_height(self.leading_at(self.size.px()))
            .letter_spacing(self.tracking);
        let paragraph = if self.mono {
            paragraph.font_family(mono_family())
        } else {
            paragraph
        };
        if self.tabular {
            paragraph.font_tabular()
        } else {
            paragraph
        }
    }

    /// A styled piece of text for a [`SelectableText`], which takes spans
    /// rather than a paragraph, so the text can be selected and copied.
    pub fn span(self, tokens: &Tokens, text: impl Into<String>) -> Span<'static> {
        self.span_in_color(self.ink.color(tokens), text.into())
    }

    /// A span in this style, coloured by a surface paint rather than an ink,
    /// as [`Self::label_in_paint`] does for a label.
    pub fn span_in_paint(
        self,
        tokens: &Tokens,
        text: impl Into<String>,
        paint: Paint,
    ) -> Span<'static> {
        self.span_in_color(paint.color(tokens), text.into())
    }

    fn span_in_color(self, color: Color, text: String) -> Span<'static> {
        let span = Span::new(crate::stress::localised(text))
            .color(color)
            .font_size(self.size.px())
            .font_weight(self.weight)
            .letter_spacing(self.tracking);
        let span = if self.mono {
            span.font_family(mono_family())
        } else {
            span
        };
        if self.tabular {
            span.font_tabular()
        } else {
            span
        }
    }

    /// Text in this style that can be selected and copied with the mouse,
    /// wrapping like a paragraph. Use it wherever the text is worth copying,
    /// such as a value, a caption or a status. It takes no search marks, as a
    /// selection takes the only highlight slot.
    pub fn selectable(self, tokens: &Tokens, text: impl Into<String>) -> SelectableText {
        // Text is never a Tab stop unless a caller asks (`select_text(..).tab_stop`):
        // a stop with no ring is a place focus disappears into.
        SelectableText::new()
            .span(self.span(tokens, text))
            .line_height(self.leading_at(self.size.px()))
            .a11y_focusable(false)
    }
}

/// A single large value: a clock, a percentage, the figure a page is about.
pub const HERO: TextStyle = TextStyle {
    size: TextSize::Hero,
    weight: FontWeight::LIGHT,
    ink: Ink::Text,
    leading: LEADING_TIGHT,
    tracking: 0.0,
    tabular: false,
    mono: false,
};

/// A page or detail title: the name at the head of an identity block or a
/// subpage.
pub const TITLE: TextStyle = TextStyle {
    size: TextSize::Display,
    weight: FontWeight::SEMI_BOLD,
    ink: Ink::Text,
    leading: LEADING_TIGHT,
    tracking: 0.0,
    tabular: false,
    mono: false,
};

/// The name of a page, at the head of its column.
pub const PAGE_TITLE: TextStyle = TextStyle {
    size: TextSize::Display,
    weight: FontWeight::MEDIUM,
    ink: Ink::Text,
    leading: LEADING_TIGHT,
    tracking: -0.3,
    tabular: false,
    mono: false,
};

/// A group title, above its card. Clearly larger and heavier than row text:
/// 16 px semibold.
pub const SECTION: TextStyle = TextStyle {
    size: TextSize::Lg,
    weight: FontWeight::SEMI_BOLD,
    ink: Ink::Text,
    leading: LEADING,
    tracking: 0.0,
    tabular: false,
    mono: false,
};

pub const HEADING: TextStyle = TextStyle {
    size: TextSize::Heading,
    weight: FontWeight::SEMI_BOLD,
    ink: Ink::Text,
    leading: LEADING,
    tracking: 0.0,
    tabular: false,
    mono: false,
};

/// Row titles and body text.
pub const BODY: TextStyle = TextStyle {
    size: TextSize::Md,
    weight: FontWeight::NORMAL,
    ink: Ink::Text,
    leading: LEADING,
    tracking: 0.0,
    tabular: false,
    mono: false,
};

/// Body text that must stand out in its row: a name or a state.
pub const EMPHASIS: TextStyle = TextStyle {
    size: TextSize::Md,
    weight: FontWeight::SEMI_BOLD,
    ink: Ink::Text,
    leading: LEADING,
    tracking: 0.0,
    tabular: false,
    mono: false,
};

/// A read-only value on the right of a row.
pub const VALUE: TextStyle = TextStyle {
    size: TextSize::Md,
    weight: FontWeight::NORMAL,
    ink: Ink::Muted,
    leading: LEADING,
    tracking: 0.0,
    tabular: false,
    mono: false,
};

/// A number that changes, such as a count or a level.
pub const NUMERIC: TextStyle = TextStyle {
    size: TextSize::Md,
    weight: FontWeight::NORMAL,
    ink: Ink::Text,
    leading: LEADING,
    tracking: 0.0,
    tabular: true,
    mono: false,
};

/// A subtitle, caption or note under a title.
pub const CAPTION: TextStyle = TextStyle {
    size: TextSize::Sm,
    weight: FontWeight::NORMAL,
    ink: Ink::Muted,
    leading: LEADING_LOOSE,
    tracking: 0.0,
    tabular: false,
    mono: false,
};

/// A badge or a count after a title.
pub const BADGE: TextStyle = TextStyle {
    size: TextSize::Xs,
    weight: FontWeight::SEMI_BOLD,
    ink: Ink::Accent,
    leading: LEADING,
    tracking: 0.0,
    tabular: false,
    mono: false,
};

/// The title of an event in a calendar grid: small, so a short event still
/// shows it, and bold, so it stands out of its tinted block.
pub const EVENT_TITLE: TextStyle = TextStyle {
    size: TextSize::Sm,
    weight: FontWeight::SEMI_BOLD,
    ink: Ink::Text,
    leading: LEADING,
    tracking: 0.0,
    tabular: false,
    mono: false,
};

/// Small capitals above a block of text, tracked out.
pub const OVERLINE: TextStyle = TextStyle {
    size: TextSize::Xs,
    weight: FontWeight::SEMI_BOLD,
    ink: Ink::Muted,
    leading: LEADING,
    tracking: TRACKING_OVERLINE,
    tabular: false,
    mono: false,
};

/// A link or an action set in text.
pub const LINK: TextStyle = TextStyle {
    size: TextSize::Md,
    weight: FontWeight::MEDIUM,
    ink: Ink::Accent,
    leading: LEADING,
    tracking: 0.0,
    tabular: false,
    mono: false,
};

/// Code: markup, attribute names and values, in the monospace face at
/// 13 px. Developer tools use it; app pages never do.
pub const CODE: TextStyle = TextStyle {
    size: TextSize::Sm,
    weight: FontWeight::NORMAL,
    ink: Ink::Text,
    leading: LEADING,
    tracking: 0.0,
    tabular: false,
    mono: true,
};

/// The terminal's face: DejaVu Sans Mono, which the sidebar terminal has always been set in. Its cells are measured in this
/// face, so a terminal keeps its columns whatever the shell's own monospace face is; [`mono_family`] stays the face of
/// everything else.
pub fn terminal_family() -> &'static str {
    "DejaVu Sans Mono"
}

/// The monospace family name, for [`TextStyle::mono`] text: Adwaita Mono, the shell's own, or the fontconfig monospace default when
/// Adwaita Mono is not installed.
pub fn mono_family() -> &'static str {
    static FAMILY: crate::computed::Computed<String> = crate::computed::Computed::new();
    FAMILY.get_or_compute(|| {
        if crate::theme::has_font_files("Adwaita Mono") {
            return "Adwaita Mono".to_string();
        }
        std::process::Command::new("fc-match")
            .args(["-f", "%{family}", "monospace"])
            .output()
            .ok()
            .and_then(|output| {
                let text = String::from_utf8_lossy(&output.stdout).into_owned();
                text.split(',').next().map(|name| name.trim().to_string())
            })
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| "monospace".to_string())
    })
}

/// A paragraph of a document the reader scales, such as a file preview of text, Markdown or mail. `size` is a
/// run-time number of pixels (the base size times the reader's zoom, a heading's multiple of it), not a design size,
/// so it is passed here and no [`TextStyle`] names it. `ink` comes from a token, read by the caller.
pub fn document_paragraph(size: f32, ink: Color) -> Paragraph {
    paragraph().color(ink).font_size(size)
}

/// A run of text of a document, at a run-time `size` in `ink`, as [`document_paragraph`] sets its paragraph.
pub fn document_span(text: impl Into<String>, size: f32, ink: Color) -> Span<'static> {
    Span::new(text.into()).color(ink).font_size(size)
}

/// `span` in the bold weight.
pub fn bold_span(span: Span<'static>) -> Span<'static> {
    span.font_weight(FontWeight::BOLD)
}

/// A single line of text in a style, for a component that has no tokens.
pub fn styled_label(style: TextStyle, text: impl Into<String>) -> Element {
    StyledLabel {
        style,
        text: text.into(),
    }
    .into()
}

#[derive(PartialEq)]
struct StyledLabel {
    style: TextStyle,
    text: String,
}

impl Component for StyledLabel {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        self.style.label(&tokens, self.text.clone())
    }
}

/// Wrapping text in a style, for a component that has no tokens.
pub fn styled_paragraph(style: TextStyle, text: impl Into<String>) -> Element {
    StyledParagraph {
        style,
        text: text.into(),
    }
    .into()
}

#[derive(PartialEq)]
struct StyledParagraph {
    style: TextStyle,
    text: String,
}

impl Component for StyledParagraph {
    fn render(&self) -> impl IntoElement {
        let tokens = use_tokens();
        self.style.paragraph(&tokens, self.text.clone())
    }
}
